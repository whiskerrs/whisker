//! `whisker-video` plays a video in a View, with ExoPlayer (Android), AVPlayer (iOS), or
//! `<video>` (Web).
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_video::Video;
//!
//! #[whisker::main]
//! fn app() -> Element {
//!     let video = ElementRef::<Video>::new();
//!     render! {
//!         View(style: css!(flex_direction: FlexDirection::Column)) {
//!             Video(element_ref: video, src: "https://example.com/clip.mp4",
//!                   style: css!(width: percent(100), height: px(240)))
//!             View(style: css!(flex_direction: FlexDirection::Row)) {
//!                 Text(value: "play",  on_tap: move |_| video.play())
//!                 Text(value: "pause", on_tap: move |_| video.pause())
//!                 Text(value: "0:10",  on_tap: move |_| video.seek(10.0))
//!             }
//!         }
//!     }
//! }
//! ```
//!
//! The View stays empty on other platforms.

/// A video that covers its box. It has no controls of its own.
///
/// An [`ElementRef`](whisker::ElementRef) of this type has the operations of [`VideoSpec`]. They
/// do nothing while the video is not on screen.
#[whisker::view]
pub struct Video {}

#[whisker::methods(Video)]
pub trait VideoSpec {
    /// The URL of the video, which starts to play by itself. Nothing plays when it is empty.
    #[prop]
    fn set_src(&self, src: &str);

    /// Starts, or goes on from the current position.
    fn play(&self);

    /// Stops at the current position.
    fn pause(&self);

    /// Moves to a position in seconds. One outside the video becomes the nearest one inside.
    fn seek(&self, seconds: f64);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::ViewContext;
    use whisker::prelude::*;
    use whisker::test::{mount, set_host, settled};

    use super::*;

    thread_local!(static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

    fn called(call: String) {
        CALLS.with_borrow_mut(|calls| calls.push(call));
    }

    struct FakeVideo;

    impl VideoSpec for FakeVideo {
        fn new(_context: ViewContext<Video>) -> Self {
            Self
        }

        fn set_src(&self, src: &str) {
            called(format!("src {src}"));
        }

        fn play(&self) {
            called("play".into());
        }

        fn pause(&self) {
            called("pause".into());
        }

        fn seek(&self, seconds: f64) {
            called(format!("seek {seconds}"));
        }
    }

    #[whisker::test]
    async fn operations_reach_the_video_after_its_source() {
        set_host::<Video, FakeVideo>();
        let video = ElementRef::<Video>::new();
        let src = signal(String::from("a.mp4"));
        mount(render! { Video(element_ref: video, src: src) });
        settled().await;
        video.seek(2.5);
        src.set("b.mp4".into());
        video.pause();
        settled().await;
        assert_eq!(
            CALLS.take(),
            ["src a.mp4", "src b.mp4", "seek 2.5", "pause"]
        );
    }
}
