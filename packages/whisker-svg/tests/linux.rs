//! Draws an SVG in a running GTK application.
#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::cell::Cell;
use std::time::Duration;

use whisker::prelude::*;
use whisker::task::spawn_local;
use whisker::time::sleep;
use whisker_linux::gtk4::{self, gio, glib, prelude::*};
use whisker_svg::Svg;

thread_local!(static SAW_RED: Cell<bool> = const { Cell::new(false) });

fn find(widget: gtk4::Widget) -> Option<gtk4::DrawingArea> {
    if let Some(area) = widget.downcast_ref::<gtk4::DrawingArea>() {
        return Some(area.clone());
    }
    std::iter::successors(widget.first_child(), |child| child.next_sibling()).find_map(find)
}

/// The BGRA pixel in the middle of the drawing.
fn middle() -> Option<[u8; 4]> {
    let area = gtk4::Window::list_toplevels().into_iter().find_map(find)?;
    let (width, height) = (area.width(), area.height());
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(&area)).snapshot(&snapshot, width.into(), height.into());
    let texture = area
        .native()?
        .renderer()?
        .render_texture(snapshot.to_node()?, None);
    let stride = texture.width() as usize * 4;
    let mut pixels = vec![0; stride * texture.height() as usize];
    texture.download(&mut pixels, stride);
    let at = stride * (texture.height() as usize / 2) + stride / 8 * 4;
    pixels[at..at + 4].try_into().ok()
}

async fn wait_for(pixel: [u8; 4]) {
    for _ in 0..500 {
        if middle() == Some(pixel) {
            return;
        }
        glib::timeout_future(Duration::from_millis(10)).await;
    }
    panic!("expected {pixel:?}, found {:?}", middle());
}

#[test]
fn an_svg_is_drawn_with_its_color() {
    gtk4::test_synced(|| {
        let script = glib::spawn_future_local(async {
            wait_for([0, 0, 255, 255]).await;
            SAW_RED.set(true);
            wait_for([255, 0, 0, 255]).await;
            gio::Application::default().unwrap().quit();
        });
        whisker_linux::run(whisker_linux::LinuxAppConfig::new("svg"), || {
            let color = signal(String::from("red"));
            on_mount(move || {
                spawn_local(async move {
                    while !SAW_RED.get() {
                        sleep(Duration::from_millis(10)).await;
                    }
                    color.set("#00f".into());
                });
            });
            let content = r#"<svg viewBox="0 0 4 4"><rect width="4" height="4" fill="currentColor"/></svg>"#;
            render! { Svg(content: content, color: color, style: css!(width: px(40), height: px(40))) }
        })
        .unwrap();
        glib::MainContext::default().block_on(script).unwrap();
    });
}
