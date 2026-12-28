use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use whisker::{Handlers, ModuleContext, ModuleError, ViewContext};
use whisker_linux::LinuxView;
use whisker_linux::gtk4::{self as gtk, cairo, gio, glib, prelude::*};

use crate::loader::{RgbaImage, fit_image, load_image};
use crate::prefetcher::PrefetcherSpec;
use crate::{ImageMode, ImageSize, ImageSpec};

#[derive(Default)]
struct ImageState {
    src: String,
    headers: BTreeMap<String, String>,
    mode: ImageMode,
    request: u64,
    decoded: Option<Arc<RgbaImage>>,
    cache: Option<(i32, i32, cairo::ImageSurface)>,
}

pub struct Image {
    area: gtk::DrawingArea,
    state: Rc<RefCell<ImageState>>,
    changed: Cell<bool>,
    handlers: Handlers<super::Image>,
}

impl LinuxView for Image {
    fn widget(&self) -> gtk::Widget {
        self.area.clone().upcast()
    }
}

impl ImageSpec for Image {
    fn new(context: ViewContext<super::Image>) -> Self {
        let area = gtk::DrawingArea::new();
        let state = Rc::new(RefCell::new(ImageState::default()));
        let draw_state = Rc::clone(&state);
        area.set_draw_func(move |area, cr, width, height| {
            let scale = area.scale_factor();
            let (pixel_width, pixel_height) = (width * scale, height * scale);
            let mut state = draw_state.borrow_mut();
            let stale =
                !matches!(&state.cache, Some((w, h, _)) if *w == pixel_width && *h == pixel_height);
            if stale {
                state.cache = surface(&state, pixel_width, pixel_height, scale)
                    .map(|surface| (pixel_width, pixel_height, surface));
            }
            if let Some((_, _, surface)) = &state.cache {
                let _ = cr.set_source_surface(surface, 0.0, 0.0);
                let _ = cr.paint();
            }
        });
        Self {
            area,
            state,
            changed: Cell::new(false),
            handlers: context.handlers,
        }
    }

    fn set_src(&self, src: &str) {
        self.state.borrow_mut().src = src.to_owned();
        self.changed.set(true);
    }

    fn set_mode(&self, mode: ImageMode) {
        let mut state = self.state.borrow_mut();
        state.mode = mode;
        state.cache = None;
        drop(state);
        self.area.queue_draw();
    }

    fn set_headers(&self, headers: BTreeMap<String, String>) {
        self.state.borrow_mut().headers = headers;
        self.changed.set(true);
    }

    fn props_applied(&self) {
        if self.changed.take() {
            self.reload();
        }
    }
}

impl Image {
    fn reload(&self) {
        let (request, src, headers) = {
            let mut state = self.state.borrow_mut();
            state.request = state.request.wrapping_add(1);
            state.decoded = None;
            state.cache = None;
            (state.request, state.src.clone(), state.headers.clone())
        };
        self.area.queue_draw();
        if src.is_empty() {
            return;
        }
        let state = Rc::downgrade(&self.state);
        let area = self.area.downgrade();
        let handlers = self.handlers.clone();
        glib::MainContext::default().spawn_local(async move {
            let Ok(result) = gio::spawn_blocking(move || load_image(&src, &headers)).await else {
                return;
            };
            finish(&state, request, result, &handlers);
            if let Some(area) = area.upgrade() {
                area.queue_draw();
            }
        });
    }
}

fn finish(
    state: &Weak<RefCell<ImageState>>,
    request: u64,
    result: Result<Arc<RgbaImage>, String>,
    handlers: &Handlers<super::Image>,
) {
    let Some(state) = state.upgrade() else {
        return;
    };
    let mut state = state.borrow_mut();
    if state.request != request {
        return;
    }
    state.cache = None;
    match result {
        Ok(image) => {
            handlers.loaded(ImageSize {
                width: image.width().into(),
                height: image.height().into(),
            });
            state.decoded = Some(image);
        }
        Err(message) => handlers.failed(message),
    }
}

fn surface(state: &ImageState, width: i32, height: i32, scale: i32) -> Option<cairo::ImageSurface> {
    let decoded = state.decoded.as_ref()?;
    let (w, h) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    let mut pixels = fit_image(decoded, state.mode, w, h).into_raw();
    // cairo's ARGB32 is premultiplied BGRA in memory on little-endian.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        let premultiply = |channel: u8| ((u16::from(channel) * alpha + 127) / 255) as u8;
        let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
        pixel[0] = premultiply(b);
        pixel[1] = premultiply(g);
        pixel[2] = premultiply(r);
    }
    let surface = cairo::ImageSurface::create_for_data(
        pixels,
        cairo::Format::ARgb32,
        width,
        height,
        width * 4,
    )
    .ok()?;
    surface.set_device_scale(f64::from(scale), f64::from(scale));
    Some(surface)
}

pub struct Prefetcher;

impl PrefetcherSpec for Prefetcher {
    fn new(_context: ModuleContext<crate::prefetcher::Prefetcher>) -> Result<Self, ModuleError> {
        Ok(Self)
    }

    fn prefetch(&self, urls: Vec<String>, headers: BTreeMap<String, String>) {
        std::thread::spawn(move || {
            for url in urls {
                let _ = load_image(&url, &headers);
            }
        });
    }
}
