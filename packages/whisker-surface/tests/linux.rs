//! Shows a surface in a running GTK application.
#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::cell::{Cell, RefCell};
use std::time::Duration;

use whisker::prelude::*;
use whisker::task::spawn_local;
use whisker::time::sleep;
use whisker_linux::gtk4::{self, gio, glib, prelude::*};
use whisker_surface::{
    FrameInfo, NativeSurface, Surface, SurfaceDelegate, SurfaceHandle, SurfaceSize, SurfaceView,
};

thread_local! {
    static STEPS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static FRAMES: Cell<u32> = const { Cell::new(0) };
}

struct Probe;

fn step(step: String) {
    STEPS.with_borrow_mut(|steps| steps.push(step));
}

impl SurfaceDelegate for Probe {
    fn created(&mut self, target: NativeSurface, size: SurfaceSize) {
        let SurfaceHandle::Dmabuf(sink) = target.handle() else {
            panic!("the platform is Linux");
        };
        let (width, height) = (size.width, size.height);
        let pixels = [255, 0, 0, 255].repeat((width * height) as usize);
        sink.present_pixels(width, height, width * 4, &pixels);
        step(format!("created {width}x{height}"));
    }

    fn resized(&mut self, size: SurfaceSize) {
        step(format!("resized {}x{}", size.width, size.height));
    }

    fn frame(&mut self, frame: FrameInfo) {
        assert!(frame.timestamp > Duration::ZERO);
        FRAMES.set(FRAMES.get() + 1);
    }

    fn destroyed(&mut self) {
        step("destroyed".into());
    }
}

fn find(widget: gtk4::Widget) -> Option<gtk4::Picture> {
    if let Some(picture) = widget.downcast_ref::<gtk4::Picture>() {
        return Some(picture.clone());
    }
    std::iter::successors(widget.first_child(), |child| child.next_sibling()).find_map(find)
}

fn is_painted() -> bool {
    let picture = gtk4::Window::list_toplevels().into_iter().find_map(find);
    picture.is_some_and(|picture| picture.paintable().is_some())
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}: {:?}", STEPS.take());
}

fn heard(expected: &str) -> bool {
    STEPS.with_borrow(|steps| steps.last().is_some_and(|step| step == expected))
}

async fn still_frames() -> u32 {
    let before = FRAMES.get();
    sleep(Duration::from_millis(200)).await;
    FRAMES.get() - before
}

#[whisker::component]
fn app() -> Element {
    let shown = RwSignal::new(true);
    let width = RwSignal::new(40);
    let surface = Surface::new(Probe);
    let driven = surface.clone();
    on_mount(move || {
        let surface = driven.clone();
        let _ = spawn_local(async move {
            until("a target", || heard("created 40x20")).await;
            assert!(is_painted());
            until("idle", || FRAMES.get() > 0).await;
            sleep(Duration::from_millis(200)).await;
            assert_eq!(still_frames().await, 0, "nobody asked");
            surface.request_frame();
            assert_eq!(still_frames().await, 1);
            surface.set_continuous(true);
            assert!(still_frames().await > 2);
            width.set(60);
            until("a new size", || heard("resized 60x20")).await;
            shown.set(false);
            until("the end", || heard("destroyed")).await;
            shown.set(true);
            until("another target", || heard("created 60x20")).await;
            step("passed".into());
            gio::Application::default().unwrap().quit();
        });
    });
    render! {
        View(style: css!(width: percent(100), height: percent(100))) {
            Show(when: move || shown.get()) {
                SurfaceView(
                    surface: surface.clone(),
                    style: computed(move || css!(width: px(width.get()), height: px(20))),
                )
            }
        }
    }
}

#[test]
fn a_surface_follows_its_view() {
    gtk4::test_synced(|| {
        // A failed assertion in the application does not end it.
        glib::timeout_add_seconds_local_once(20, || gio::Application::default().unwrap().quit());
        whisker_linux::run(whisker_linux::LinuxAppConfig::new("surface"), || {
            render! { App() }
        })
        .unwrap();
        let expected = [
            "created 40x20",
            "resized 60x20",
            "destroyed",
            "created 60x20",
            "passed",
            "destroyed",
        ];
        assert_eq!(STEPS.take(), expected);
    });
}
