//! The app's function for messages that arrive in the background.
use crate::RemoteMessage;
use std::pin::Pin;

/// What [`background_handler!`](crate::background_handler) registers.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct BackgroundHandler {
    pub name: &'static str,
    pub run: fn(RemoteMessage) -> BoxedFuture,
}

#[doc(hidden)]
pub type BoxedFuture = Pin<Box<dyn Future<Output = ()>>>;

#[cfg(not(target_arch = "wasm32"))]
#[linkme::distributed_slice]
#[doc(hidden)]
pub static BACKGROUND_HANDLERS: [BackgroundHandler];

/// Choose the function that receives messages while the app is in the background or not running.
///
/// The function is `async`, takes a [`RemoteMessage`] and returns nothing. An app registers one.
///
/// ```ignore
/// use whisker_firebase::messaging::{RemoteMessage, background_handler};
///
/// async fn handle(message: RemoteMessage) {
///     save(&message.data).await;
/// }
///
/// background_handler!(handle);
/// ```
///
/// - It receives data-only messages. On iOS the server also sets `content-available`. The system
///   shows the other messages itself.
/// - `app()` does not run for it, so setup that both need belongs in `whisker::runtime_local!`.
///   Views and window functions such as `whisker::viewport()` are not available.
/// - It is dropped after 20 seconds on Android and 25 seconds on iOS, with the tasks it started.
/// - In the foreground, [`Messaging::on_message`](crate::Messaging::on_message) receives the
///   message instead.
///
/// # Panics
///
/// The first use of messaging panics when the app registers two.
#[macro_export]
macro_rules! background_handler {
    ($handler:path) => {
        const _: () = {
            #[allow(dead_code)]
            const HANDLER: $crate::__private::BackgroundHandler =
                $crate::__private::BackgroundHandler {
                    name: ::std::concat!(::std::module_path!(), "::", ::std::stringify!($handler)),
                    run: |message| {
                        let mut message = ::std::option::Option::Some(message);
                        // Hot Reload replaces the closure, so it also chooses the vtable.
                        $crate::__private::call(move || -> $crate::__private::BoxedFuture {
                            let message = message.take().expect("runs once");
                            ::std::boxed::Box::pin($handler(message))
                        })
                    },
                };

            #[cfg(not(target_arch = "wasm32"))]
            #[$crate::__private::linkme::distributed_slice($crate::__private::BACKGROUND_HANDLERS)]
            #[linkme(crate = $crate::__private::linkme)]
            static REGISTERED: $crate::__private::BackgroundHandler = HANDLER;
        };
    };
}

/// The one that the app has registered.
pub(crate) fn handler() -> Option<BackgroundHandler> {
    #[cfg(not(target_arch = "wasm32"))]
    return only(&BACKGROUND_HANDLERS);
    #[cfg(target_arch = "wasm32")]
    None
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn only(registered: &[BackgroundHandler]) -> Option<BackgroundHandler> {
    if registered.len() > 1 {
        let names: Vec<_> = registered.iter().map(|handler| handler.name).collect();
        panic!(
            "an app can use `background_handler!` once: {}",
            names.join(", ")
        );
    }
    registered.first().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn handle(_: RemoteMessage) {}

    const HANDLER: BackgroundHandler = BackgroundHandler {
        name: "app::handle",
        run: |message| Box::pin(handle(message)),
    };

    #[test]
    fn an_app_can_have_none() {
        assert!(only(&[]).is_none());
        assert_eq!(only(&[HANDLER]).unwrap().name, "app::handle");
    }

    #[test]
    #[should_panic = "once: app::handle, app::other"]
    fn two_handlers_are_named() {
        let name = "app::other";
        only(&[HANDLER, BackgroundHandler { name, ..HANDLER }]);
    }
}
