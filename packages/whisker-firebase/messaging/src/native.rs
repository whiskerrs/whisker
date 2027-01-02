//! What crosses to Kotlin and Swift.
use crate::{
    AuthorizationStatus, FirebaseError, ForegroundPresentation, ListenerRegistration,
    PermissionOptions, RemoteMessage, Result, SERVICE, background,
};
use std::collections::BTreeMap;
use whisker::{ModuleError, RwSignal};
use whisker_firebase_core::__private::{Callback, describe, listen};

type HostResult<T> = std::result::Result<T, NativeError>;

#[whisker::module]
pub(crate) struct MessagingClient {}

#[whisker::methods(MessagingClient)]
pub(crate) trait MessagingClientSpec {
    fn new() -> Result<Self, NativeError>;
    async fn request_permission(
        &self,
        options: PermissionOptions,
    ) -> Result<AuthorizationStatus, NativeError>;
    async fn authorization_status(&self) -> Result<AuthorizationStatus, NativeError>;
    async fn token(&self) -> Result<String, NativeError>;
    async fn delete_token(&self) -> Result<(), NativeError>;
    fn apns_token(&self) -> Result<Option<String>, NativeError>;
    async fn subscribe(&self, topic: &str) -> Result<(), NativeError>;
    async fn unsubscribe(&self, topic: &str) -> Result<(), NativeError>;
    fn is_auto_init_enabled(&self) -> Result<bool, NativeError>;
    fn set_auto_init_enabled(&self, enabled: bool) -> Result<(), NativeError>;
    fn set_foreground_presentation(
        &self,
        options: ForegroundPresentation,
    ) -> Result<(), NativeError>;
    async fn take_initial_message(&self) -> Result<Option<MessageData>, NativeError>;
}

#[whisker::handlers]
impl MessagingClient {
    /// `false` when the app has no function for it.
    async fn on_background_message(message: MessageData) -> bool {
        let Some(handler) = background::handler() else {
            return false;
        };
        (handler.run)(message.into()).await;
        true
    }
}

/// Listens until it ends.
#[whisker::module]
struct MessageListener {
    callback: RwSignal<Callback<RemoteMessage>>,
}

#[whisker::methods(MessageListener)]
trait MessageListenerSpec {
    fn new() -> Result<Self, NativeError>;
}

#[whisker::handlers]
impl MessageListener {
    fn on_message(&self, message: MessageData) {
        Callback::call(self.callback, message.into());
    }
}

/// Listens until it ends.
#[whisker::module]
struct TokenListener {
    callback: RwSignal<Callback<String>>,
}

#[whisker::methods(TokenListener)]
trait TokenListenerSpec {
    fn new() -> Result<Self, NativeError>;
}

#[whisker::handlers]
impl TokenListener {
    fn on_refresh(&self, token: String) {
        Callback::call(self.callback, token);
    }
}

/// Listens until it ends. A tap that it has not taken by then becomes the initial message.
#[whisker::module]
struct TapListener {
    callback: RwSignal<Callback<RemoteMessage>>,
}

#[whisker::methods(TapListener)]
trait TapListenerSpec {
    fn new() -> Result<Self, NativeError>;
    fn take(&self) -> Result<Option<MessageData>, NativeError>;
}

#[whisker::handlers]
impl TapListener {
    fn on_tap(&self) {
        if let Ok(Some(message)) = self.take() {
            Callback::call(self.callback, message.into());
        }
    }
}

/// An error of the Host. Its code belongs to [`FirebaseError`].
#[whisker::data]
#[derive(Clone, Debug)]
pub(crate) struct NativeError {
    code: String,
    message: String,
}

#[whisker::data]
#[derive(Clone, Default)]
pub(crate) struct MessageData {
    pub message_id: Option<String>,
    pub from: Option<String>,
    pub collapse_key: Option<String>,
    pub sent_millis: Option<i64>,
    pub data: BTreeMap<String, String>,
    pub notification: Option<NotificationData>,
}

#[whisker::data]
#[derive(Clone, Default)]
pub(crate) struct NotificationData {
    pub title: Option<String>,
    pub body: Option<String>,
    pub image_url: Option<String>,
}

whisker::runtime_local! {
    static CLIENT: HostResult<MessagingClient> = MessagingClient::new();
}

/// `Messaging` can be sent to another thread, where nothing can reach the Host.
pub(crate) fn client() -> HostResult<MessagingClient> {
    match whisker::runtime_dispatcher() {
        Some(_) => CLIENT.with(Clone::clone),
        None => Err(ModuleError::Unavailable.into()),
    }
}

pub(crate) fn on_message(
    callback: impl Fn(RemoteMessage) + 'static,
) -> Result<ListenerRegistration> {
    listen::<_, NativeError>(|| {
        let listener = MessageListener::new()?;
        listener.callback.set(Callback::new(callback));
        Ok(listener.shared())
    })
}

pub(crate) fn on_token_refresh(
    callback: impl Fn(String) + 'static,
) -> Result<ListenerRegistration> {
    listen::<_, NativeError>(|| {
        let listener = TokenListener::new()?;
        listener.callback.set(Callback::new(callback));
        Ok(listener.shared())
    })
}

pub(crate) fn on_tap(callback: impl Fn(RemoteMessage) + 'static) -> Result<ListenerRegistration> {
    listen::<_, NativeError>(|| {
        let listener = TapListener::new()?;
        listener.callback.set(Callback::new(callback));
        Ok(listener.shared())
    })
}

impl From<ModuleError> for NativeError {
    fn from(error: ModuleError) -> Self {
        let (code, message) = describe(error);
        Self { code, message }
    }
}

impl From<NativeError> for FirebaseError {
    fn from(error: NativeError) -> Self {
        Self::new(SERVICE, error.code, error.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use whisker::test::{set_host, settled};
    use whisker::{Handlers, ModuleContext};

    struct Taps {
        handlers: Handlers<TapListener>,
        untaken: RefCell<Vec<MessageData>>,
    }

    impl TapListenerSpec for Taps {
        fn new(context: ModuleContext<TapListener>) -> HostResult<Self> {
            Ok(Self {
                handlers: context.handlers,
                untaken: RefCell::default(),
            })
        }

        fn take(&self) -> HostResult<Option<MessageData>> {
            Ok(self.untaken.borrow_mut().pop())
        }
    }

    #[whisker::test]
    async fn a_tap_is_taken_from_the_host_until_the_registration_ends() {
        let taps = set_host::<TapListener, Taps>();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let seen = opened.clone();
        let registration = on_tap(move |message| seen.borrow_mut().push(message)).unwrap();
        let host = &taps.alive()[0];
        host.untaken.borrow_mut().push(MessageData {
            message_id: Some("m1".into()),
            from: Some(String::new()),
            sent_millis: Some(1_700_000_000_000),
            data: [("kind".into(), "chat".into())].into(),
            notification: Some(NotificationData {
                title: Some("Hi".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        host.handlers.on_tap();
        settled().await;
        let message = opened.borrow_mut().pop().unwrap();
        assert_eq!(message.message_id.as_deref(), Some("m1"));
        assert_eq!(message.from, None);
        assert_eq!(message.sent_time.unwrap().seconds(), 1_700_000_000);
        assert_eq!(message.data["kind"], "chat");
        assert_eq!(message.notification.unwrap().title.as_deref(), Some("Hi"));

        drop(registration);
        settled().await;
        assert!(taps.alive().is_empty());
    }

    thread_local! {
        static HANDLED: RefCell<Vec<RemoteMessage>> = RefCell::default();
    }

    async fn handle(message: RemoteMessage) {
        HANDLED.with_borrow_mut(|handled| handled.push(message));
    }

    crate::background_handler!(handle);

    #[whisker::test]
    async fn the_registered_function_gets_a_background_message() {
        let handled = MessagingClient::on_background_message(MessageData {
            data: [("kind".into(), "chat".into())].into(),
            ..Default::default()
        });
        assert!(handled.await);
        assert_eq!(HANDLED.take()[0].data["kind"], "chat");
        let name = background::handler().unwrap().name;
        assert_eq!(name, "whisker_firebase_messaging::native::tests::handle");
    }

    #[whisker::test]
    async fn a_platform_without_firebase_reports_it() {
        let error = on_message(|_| {}).unwrap_err();
        assert_eq!(error.code, "unsupported-platform");
    }
}
