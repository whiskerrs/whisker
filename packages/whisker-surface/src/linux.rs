//! GTK cannot hand a child window to a renderer, so the renderer presents finished frames through a
//! [`DmabufSink`] and this widget shows them as textures.

use std::cell::Cell;
use std::os::fd::AsRawFd;
use std::rc::Rc;

use whisker::{DmabufPresenter, ViewContext};
use whisker_linux::LinuxView;
use whisker_linux::gtk4::{self as gtk, gdk, glib, prelude::*};

use crate::{DmabufFrame, DmabufSink, NativeSurface, SurfaceHandle, TargetViewSpec};

pub struct TargetView(Rc<State>);

/// Only a frame calls Rust, except for `destroyed`, which cannot wait.
struct State {
    context: ViewContext<super::TargetView>,
    picture: gtk::Picture,
    frame_requested: Cell<bool>,
    /// `None` while Rust has no target.
    size: Cell<Option<(i32, i32, i32)>>,
}

impl LinuxView for TargetView {
    fn widget(&self) -> gtk::Widget {
        self.0.picture.clone().upcast()
    }
}

impl TargetViewSpec for TargetView {
    fn new(context: ViewContext<super::TargetView>) -> Self {
        let picture = gtk::Picture::new();
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Fill);
        let state = Rc::new(State {
            context,
            picture,
            frame_requested: Cell::new(false),
            size: Cell::new(None),
        });
        let realized = Rc::downgrade(&state);
        state.picture.connect_realize(move |_| {
            if let Some(state) = realized.upgrade() {
                state.request_frame();
            }
        });
        Self(state)
    }

    fn set_texture_view(&self, _texture_view: bool) {}

    fn request_frame(&self) {
        self.0.request_frame();
    }
}

impl Drop for TargetView {
    fn drop(&mut self) {
        if self.0.size.take().is_some() {
            self.0.context.handlers.destroyed();
        }
    }
}

impl State {
    fn request_frame(self: &Rc<Self>) {
        if self.frame_requested.replace(true) {
            return;
        }
        let state = Rc::downgrade(self);
        self.context.request_frame(move |time| {
            let Some(state) = state.upgrade() else {
                return;
            };
            state.frame_requested.set(false);
            if state.frame(time) {
                state.request_frame();
            }
        });
    }

    /// Returns whether to run again on the next frame.
    fn frame(&self, time: f64) -> bool {
        let picture = &self.picture;
        let scale = picture.scale_factor().max(1);
        let (width, height) = (picture.width() * scale, picture.height() * scale);
        if width <= 0 || height <= 0 {
            return true;
        }
        let handlers = &self.context.handlers;
        let size = Some((width, height, scale));
        let old = self.size.replace(size);
        if old.is_none() {
            let sink = DmabufSink::new(Presenter {
                picture: picture.downgrade(),
            });
            let surface = NativeSurface::__new(SurfaceHandle::Dmabuf(sink), None);
            handlers.created(surface, width, height, scale as f32);
        } else if old != size {
            handlers.resized(width, height, scale as f32);
        }
        // A resize settles after one more allocation, so keep ticking until the size holds.
        handlers.frame(time).unwrap_or(false) || old != size
    }
}

struct Presenter {
    picture: glib::WeakRef<gtk::Picture>,
}

impl DmabufPresenter for Presenter {
    fn present(&self, frame: DmabufFrame) -> bool {
        let Some(picture) = self.picture.upgrade() else {
            return false;
        };
        let builder = gdk::DmabufTextureBuilder::new()
            .set_display(&picture.display())
            .set_width(frame.width)
            .set_height(frame.height)
            .set_fourcc(frame.fourcc)
            .set_modifier(frame.modifier)
            .set_premultiplied(true)
            .set_n_planes(frame.planes.len() as u32);
        let DmabufFrame {
            planes, release, ..
        } = frame;
        // SAFETY: the planes' fds stay open until GTK calls the release closure, which owns them.
        let texture = unsafe {
            let builder = planes
                .iter()
                .enumerate()
                .fold(builder, |builder, (index, plane)| {
                    let index = index as u32;
                    builder
                        .set_fd(index, plane.fd.as_raw_fd())
                        .set_offset(index, plane.offset)
                        .set_stride(index, plane.stride)
                });
            builder.build_with_release_func(move || {
                drop(planes);
                if let Some(release) = release {
                    release();
                }
            })
        };
        match texture {
            Ok(texture) => {
                picture.set_paintable(Some(&texture));
                true
            }
            Err(_) => false,
        }
    }

    fn modifiers(&self, fourcc: u32) -> Vec<u64> {
        let Some(picture) = self.picture.upgrade() else {
            return Vec::new();
        };
        let formats = picture.display().dmabuf_formats();
        (0..formats.n_formats())
            .map(|index| formats.format(index))
            .filter(|(format, _)| *format == fourcc)
            .map(|(_, modifier)| modifier)
            .collect()
    }

    fn present_pixels(&self, width: u32, height: u32, stride: u32, pixels: &[u8]) {
        let Some(picture) = self.picture.upgrade() else {
            return;
        };
        let bytes = glib::Bytes::from(pixels);
        let texture = gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &bytes,
            stride as usize,
        );
        picture.set_paintable(Some(&texture));
    }
}
