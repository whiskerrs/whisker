//! Loads images from a local server in a running GTK application.
#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Cursor, Write};
use std::net::TcpListener;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use whisker::prelude::*;
use whisker::task::spawn_local;
use whisker::time::sleep;
use whisker_image::{Image, ImageMode, ImageSize, prefetch};
use whisker_linux::gtk4::{self, gio, glib, prelude::*};

static ADDRESS: OnceLock<String> = OnceLock::new();
static REQUESTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
thread_local!(static HEARD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

/// Answers with a blue image when `X-Key` is `open`, and records the paths that were asked for.
fn serve() {
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 4, image::Rgba([0, 0, 255, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    ADDRESS.set(address).unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let head: Vec<String> = BufReader::new(&stream)
                .lines()
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
                .collect();
            let path = head[0].split(' ').nth(1).unwrap().to_owned();
            REQUESTS.lock().unwrap().push(path);
            let open = head.iter().any(|line| line == "X-Key: open");
            let (status, body) = match open {
                true => ("200 OK", png.get_ref().as_slice()),
                false => ("403 Forbidden", [].as_slice()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });
}

fn find(widget: gtk4::Widget) -> Option<gtk4::DrawingArea> {
    if let Some(area) = widget.downcast_ref::<gtk4::DrawingArea>() {
        return Some(area.clone());
    }
    std::iter::successors(widget.first_child(), |child| child.next_sibling()).find_map(find)
}

/// The BGRA pixels at the top and in the middle of the drawing.
fn pixels() -> Option<[[u8; 4]; 2]> {
    let area = gtk4::Window::list_toplevels().into_iter().find_map(find)?;
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(&area)).snapshot(
        &snapshot,
        area.width().into(),
        area.height().into(),
    );
    let bounds = gtk4::graphene::Rect::new(0.0, 0.0, area.width() as f32, area.height() as f32);
    let texture = area
        .native()?
        .renderer()?
        .render_texture(snapshot.to_node()?, Some(&bounds));
    let stride = texture.width() as usize * 4;
    let mut pixels = vec![0; stride * texture.height() as usize];
    texture.download(&mut pixels, stride);
    let row = |row: usize| {
        let at = stride * row + stride / 8 * 4;
        pixels[at..at + 4].try_into().unwrap()
    };
    Some([row(1), row(texture.height() as usize / 2)])
}

async fn wait_for(expected: [[u8; 4]; 2]) {
    for _ in 0..500 {
        if pixels() == Some(expected) {
            return;
        }
        glib::timeout_future(Duration::from_millis(10)).await;
    }
    panic!("expected {expected:?}, found {:?}", pixels());
}

async fn wait_for_events(count: usize) {
    for _ in 0..500 {
        if HEARD.with_borrow(Vec::len) >= count {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("heard only {:?}", HEARD.take());
}

#[test]
fn an_image_is_loaded_with_its_headers_and_drawn_in_its_mode() {
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    const EMPTY: [u8; 4] = [0; 4];
    serve();
    gtk4::test_synced(|| {
        let script = glib::spawn_future_local(async {
            wait_for([EMPTY, BLUE]).await;
            HEARD.with_borrow_mut(|heard| heard.push("drawn".into()));
            wait_for([BLUE, BLUE]).await;
            gio::Application::default().unwrap().quit();
        });
        whisker_linux::run(whisker_linux::LinuxAppConfig::new("image"), || {
            let address = ADDRESS.get().unwrap();
            let src = signal(format!("{address}/locked.png"));
            let headers = signal(BTreeMap::new());
            let mode = signal(ImageMode::AspectFit);
            let warm = format!("{address}/warm.png");
            on_mount(move || {
                spawn_local(async move {
                    wait_for_events(1).await;
                    let open = BTreeMap::from([("X-Key".to_owned(), "open".to_owned())]);
                    prefetch(vec![warm.clone()], open.clone());
                    sleep(Duration::from_millis(500)).await;
                    assert_eq!(REQUESTS.lock().unwrap().last().unwrap(), "/warm.png");
                    src.set(warm);
                    headers.set(open);
                    wait_for_events(3).await;
                    mode.set(ImageMode::AspectFill);
                });
            });
            let hear = |event: String| HEARD.with_borrow_mut(|heard| heard.push(event));
            render! {
                Image(
                    src: src,
                    headers: headers,
                    mode: mode,
                    on_load: move |size: ImageSize| hear(format!("{}x{}", size.width, size.height)),
                    on_error: hear,
                    style: css!(width: px(40), height: px(40)),
                )
            }
        })
        .unwrap();
        glib::MainContext::default().block_on(script).unwrap();
        let heard = HEARD.take();
        assert!(heard[0].contains("403"), "{heard:?}");
        assert_eq!(heard[1..], ["8x4", "drawn"]);
    });
    assert_eq!(*REQUESTS.lock().unwrap(), ["/locked.png", "/warm.png"]);
}
