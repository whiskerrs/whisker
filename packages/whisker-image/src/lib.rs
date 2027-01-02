//! Shows images from the network and from files.
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_image::{Image, ImageMode};
//!
//! render! {
//!     Image(
//!         src: "https://example.com/cover.jpg",
//!         mode: ImageMode::AspectFit,
//!         on_error: |message| eprintln!("{message}"),
//!         style: css!(width: px(240), height: px(240), border_radius: px(8)),
//!     )
//! }
//! ```
//!
//! [`Image`] has no size of its own, so `style` or the layout around it has to give it one.
//! [`prefetch`] loads images before they are shown.
//!
//! | Platform | View | Loading and caching |
//! |---|---|---|
//! | iOS | `UIImageView` | [Kingfisher](https://github.com/onevcat/Kingfisher) |
//! | macOS | `NSImageView` | Kingfisher |
//! | Android | `ImageView` | [Coil](https://coil-kt.github.io/coil/) |
//! | Web | `<img>` | The browser |
//! | Linux | Drawn with cairo | A background thread and a cache of 64 decoded images |
//! | Windows | Drawn with Direct2D | WinHTTP and WIC, with a cache of 64 decoded images |

use std::collections::BTreeMap;

use whisker::EventCallback;

#[cfg(all(target_os = "linux", feature = "gtk"))]
mod linux;
#[cfg(all(target_os = "linux", feature = "gtk"))]
mod loader;
mod prefetcher;

pub use prefetcher::prefetch;

/// How an [`Image`] fills its box when the two have different shapes.
#[whisker::data]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ImageMode {
    /// Keeps the shape and fills the box, cutting off what does not fit.
    #[default]
    AspectFill,
    /// Keeps the shape and shows all of the image, leaving the rest of the box empty.
    AspectFit,
    /// Stretches the image to the box.
    ScaleToFill,
    /// Shows the image at its own size in the middle.
    Center,
}

/// The size in pixels that `on_load` of an [`Image`] receives.
///
/// Android gives the size after it was reduced for the View, the others that of the source.
#[whisker::data]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct ImageSize {
    pub width: f64,
    pub height: f64,
}

/// An image from a URL or a file.
///
/// - `on_load` receives the [`ImageSize`] when the image is on screen.
/// - `on_error` receives the reason when it could not be loaded.
#[whisker::view]
pub struct Image {
    on_load: EventCallback<ImageSize>,
    on_error: EventCallback<String>,
}

#[whisker::methods(Image)]
pub trait ImageSpec {
    /// An `https://`, `http://` or `file://` URL. Nothing is shown when it is empty.
    #[prop]
    fn set_src(&self, src: &str);

    #[prop(default = ImageMode::AspectFill)]
    fn set_mode(&self, mode: ImageMode);

    /// Headers of the request, for example the `Referer` that some servers require. A change loads
    /// the image again. The Web cannot send them and reports an error instead.
    #[prop(default = BTreeMap::new())]
    fn set_headers(&self, headers: BTreeMap<String, String>);
}

#[whisker::handlers]
impl Image {
    fn loaded(&self, size: ImageSize) {
        self.on_load.run(size);
    }

    fn failed(&self, message: String) {
        self.on_error.run(message);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use whisker::prelude::*;
    use whisker::runtime::value::WhiskerValue;
    use whisker::test::{mount, set_host, settled};
    use whisker::{Handlers, ViewContext};

    use super::*;

    struct Fake {
        calls: RefCell<Vec<String>>,
        handlers: Handlers<Image>,
    }

    impl Fake {
        fn called(&self, call: String) {
            self.calls.borrow_mut().push(call);
        }
    }

    impl ImageSpec for Fake {
        fn new(context: ViewContext<Image>) -> Self {
            Self {
                calls: RefCell::default(),
                handlers: context.handlers,
            }
        }

        fn set_src(&self, src: &str) {
            self.called(format!("src {src}"));
        }

        fn set_mode(&self, mode: ImageMode) {
            self.called(format!("mode {mode:?}"));
        }

        fn set_headers(&self, headers: BTreeMap<String, String>) {
            self.called(format!("headers {headers:?}"));
        }

        fn props_applied(&self) {
            self.called("applied".into());
        }
    }

    #[whisker::test]
    async fn only_src_is_required() {
        let images = set_host::<Image, Fake>();
        mount(render! { Image(src: "a.png") });
        settled().await;
        let image = &images.alive()[0];
        assert_eq!(
            image.calls.take(),
            ["src a.png", "mode AspectFill", "headers {}", "applied"]
        );
        image.handlers.failed("nobody listens".into());
        settled().await;
    }

    #[whisker::test]
    async fn the_source_and_its_headers_change_together() {
        let images = set_host::<Image, Fake>();
        let page = signal(1);
        mount(render! {
            Image(
                src: computed(move || format!("{}.png", page.get())),
                headers: computed(move || {
                    BTreeMap::from([("Referer".into(), format!("https://example.com/{}", page.get()))])
                }),
            )
        });
        settled().await;
        let image = &images.alive()[0];
        image.calls.take();
        page.set(2);
        settled().await;
        let mut calls = image.calls.take();
        assert_eq!(calls.pop().unwrap(), "applied");
        calls.sort();
        assert_eq!(
            calls,
            [
                r#"headers {"Referer": "https://example.com/2"}"#,
                "src 2.png"
            ]
        );
    }

    #[whisker::test]
    async fn the_app_hears_how_loading_ended() {
        let images = set_host::<Image, Fake>();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let (loaded, failed) = (heard.clone(), heard.clone());
        mount(render! {
            Image(
                src: "a.png",
                on_load: move |size: ImageSize| {
                    loaded.borrow_mut().push(format!("{}x{}", size.width, size.height));
                },
                on_error: move |message| failed.borrow_mut().push(message),
            )
        });
        settled().await;
        let image = &images.alive()[0];
        image.handlers.failed("status code 403".into());
        image.handlers.loaded(ImageSize {
            width: 640.0,
            height: 480.0,
        });
        settled().await;
        assert_eq!(*heard.borrow(), ["status code 403", "640x480"]);
    }

    #[whisker::test]
    async fn a_view_in_cpp_calls_handlers_by_name() {
        use whisker::__module::{Arguments, Object};

        let _images = set_host::<Image, Fake>();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let (loaded, failed) = (heard.clone(), heard.clone());
        let image = ElementRef::<Image>::new();
        mount(render! {
            Image(
                element_ref: image,
                src: "a.png",
                on_load: move |size| loaded.borrow_mut().push(format!("{size:?}")),
                on_error: move |message| failed.borrow_mut().push(message),
            )
        });
        settled().await;
        let events = Image::HANDLERS.unwrap().events;
        let size = WhiskerValue::map([
            ("width", WhiskerValue::Float(640.0)),
            ("height", WhiskerValue::Int(480)),
        ]);
        let reason = WhiskerValue::String("404".into());
        for (event, value) in events.iter().zip([&size, &reason]) {
            assert!((event.run)(*image, &Arguments::of(value), None).is_some());
        }
        assert!((events[0].run)(*image, &Arguments::of(&reason), None).is_none());
        settled().await;
        assert_eq!(
            events.iter().map(|event| event.name).collect::<Vec<_>>(),
            ["loaded", "failed"]
        );
        assert_eq!(
            *heard.borrow(),
            ["ImageSize { width: 640.0, height: 480.0 }", "404"]
        );
    }
}
