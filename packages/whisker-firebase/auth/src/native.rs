//! What crosses to Kotlin and Swift.
use crate::{
    AdditionalUserInfo, AuthCredential, FirebaseError, ListenerRegistration, PhoneVerification,
    ResendToken, Result, SERVICE, Timestamp, User, UserCredential, UserInfo, UserMetadata,
};
use whisker::{ModuleError, RwSignal};
use whisker_firebase_core::__private::{Callback, describe, listen};

type HostResult<T> = std::result::Result<T, NativeError>;

#[whisker::module]
pub(crate) struct AuthClient {}

/// A method with a `uid` acts on the current user, and fails if it is another one.
#[whisker::methods(AuthClient)]
pub(crate) trait AuthClientSpec {
    fn new() -> Result<Self, NativeError>;
    fn use_emulator(&self, host: &str, port: i32) -> Result<(), NativeError>;
    fn current_user(&self) -> Result<Option<UserData>, NativeError>;
    async fn sign_in_anonymously(&self) -> Result<SignInData, NativeError>;
    async fn sign_in_with_email(
        &self,
        email: &str,
        password: &str,
    ) -> Result<SignInData, NativeError>;
    async fn create_user(&self, email: &str, password: &str) -> Result<SignInData, NativeError>;
    async fn sign_in_with_custom_token(&self, token: &str) -> Result<SignInData, NativeError>;
    async fn sign_in_with_credential(
        &self,
        credential: CredentialData,
    ) -> Result<SignInData, NativeError>;
    async fn verify_phone_number(
        &self,
        phone_number: &str,
        resend_token: Option<&str>,
    ) -> Result<PhoneResult, NativeError>;
    fn set_app_verification_disabled(&self, disabled: bool) -> Result<(), NativeError>;
    async fn send_password_reset_email(&self, email: &str) -> Result<(), NativeError>;
    fn sign_out(&self) -> Result<(), NativeError>;
    async fn id_token(&self, uid: &str, force_refresh: bool) -> Result<String, NativeError>;
    async fn reload(&self, uid: &str) -> Result<UserData, NativeError>;
    async fn update_profile(
        &self,
        uid: &str,
        display_name: TextChange,
        photo_url: TextChange,
    ) -> Result<UserData, NativeError>;
    async fn update_password(&self, uid: &str, password: &str) -> Result<(), NativeError>;
    async fn verify_before_update_email(&self, uid: &str, email: &str) -> Result<(), NativeError>;
    async fn send_email_verification(&self, uid: &str) -> Result<(), NativeError>;
    async fn delete_user(&self, uid: &str) -> Result<(), NativeError>;
    async fn link_with_credential(
        &self,
        uid: &str,
        credential: CredentialData,
    ) -> Result<SignInData, NativeError>;
    async fn reauthenticate_with_credential(
        &self,
        uid: &str,
        credential: CredentialData,
    ) -> Result<SignInData, NativeError>;
}

/// Listens until it ends.
#[whisker::module]
struct UserListener {
    callback: RwSignal<Callback<Option<User>>>,
}

#[whisker::methods(UserListener)]
trait UserListenerSpec {
    fn new(include_token_changes: bool) -> Result<Self, NativeError>;
}

#[whisker::handlers]
impl UserListener {
    fn on_change(&self, user: Option<UserData>) {
        Callback::call(self.callback, user.map(User::from));
    }
}

/// An error of the Host. Its code belongs to [`FirebaseError`], or is an error name of the SDKs.
#[whisker::data]
#[derive(Clone, Debug)]
pub(crate) struct NativeError {
    code: String,
    message: String,
}

#[whisker::data]
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum CredentialData {
    Email {
        email: String,
        password: String,
    },
    Phone {
        verification_id: String,
        sms_code: String,
    },
    /// A number that Android verified without a code. The Host keeps the credential.
    VerifiedPhone {
        handle: String,
    },
    Tokens {
        provider: String,
        id_token: Option<String>,
        access_token: Option<String>,
        raw_nonce: Option<String>,
    },
}

#[whisker::data]
pub(crate) enum PhoneResult {
    CodeSent {
        verification_id: String,
        resend_token: Option<String>,
    },
    Verified {
        handle: String,
    },
}

#[whisker::data]
pub(crate) enum TextChange {
    Keep,
    Clear,
    Set(String),
}

#[whisker::data]
#[derive(Clone)]
pub(crate) struct UserData {
    pub uid: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub photo_url: Option<String>,
    pub phone_number: Option<String>,
    pub email_verified: bool,
    pub is_anonymous: bool,
    pub provider_data: Vec<UserInfo>,
    pub created_millis: Option<i64>,
    pub last_sign_in_millis: Option<i64>,
}

#[whisker::data]
pub(crate) struct SignInData {
    pub user: UserData,
    pub additional_user_info: Option<AdditionalUserInfo>,
}

whisker::runtime_local! {
    static CLIENT: HostResult<AuthClient> = AuthClient::new();
}

/// `Auth` can be sent to another thread, where nothing can reach the Host.
pub(crate) fn client() -> HostResult<AuthClient> {
    match whisker::runtime_dispatcher() {
        Some(_) => CLIENT.with(Clone::clone),
        None => Err(ModuleError::Unavailable.into()),
    }
}

pub(crate) fn listen_user(
    include_token_changes: bool,
    callback: impl Fn(Option<User>) + 'static,
) -> Result<ListenerRegistration> {
    listen::<_, NativeError>(|| {
        let listener = UserListener::new(include_token_changes)?;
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

/// Codes follow the JavaScript SDK (`invalid-credential`, `email-already-in-use`, …);
/// the Android/iOS `ERROR_WRONG_PASSWORD` form is normalized to `wrong-password`.
impl From<NativeError> for FirebaseError {
    fn from(error: NativeError) -> Self {
        let code = match error.code.strip_prefix("ERROR_") {
            Some(name) => name.to_ascii_lowercase().replace('_', "-"),
            None => error.code,
        };
        Self::new(SERVICE, code, error.message)
    }
}

impl From<UserData> for User {
    fn from(user: UserData) -> Self {
        let time = |millis: Option<i64>| Timestamp::from_millis(millis?).ok();
        Self {
            uid: user.uid,
            email: user.email,
            display_name: user.display_name,
            photo_url: user.photo_url,
            phone_number: user.phone_number,
            email_verified: user.email_verified,
            is_anonymous: user.is_anonymous,
            provider_data: user.provider_data,
            metadata: UserMetadata {
                creation_time: time(user.created_millis),
                last_sign_in_time: time(user.last_sign_in_millis),
            },
        }
    }
}

impl From<SignInData> for UserCredential {
    fn from(result: SignInData) -> Self {
        Self {
            user: result.user.into(),
            additional_user_info: result.additional_user_info,
        }
    }
}

impl From<PhoneResult> for PhoneVerification {
    fn from(result: PhoneResult) -> Self {
        match result {
            PhoneResult::CodeSent {
                verification_id,
                resend_token,
            } => Self::CodeSent {
                verification_id,
                resend: ResendToken(resend_token),
            },
            PhoneResult::Verified { handle } => {
                Self::Verified(AuthCredential(CredentialData::VerifiedPhone { handle }))
            }
        }
    }
}

impl From<&Option<Option<String>>> for TextChange {
    fn from(change: &Option<Option<String>>) -> Self {
        match change {
            None => Self::Keep,
            Some(None) => Self::Clear,
            Some(Some(text)) => Self::Set(text.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Auth;
    use std::cell::RefCell;
    use std::rc::Rc;
    use whisker::test::{set_host, settled};
    use whisker::{Handlers, ModuleContext};

    struct Users(Handlers<UserListener>, bool);

    impl UserListenerSpec for Users {
        fn new(context: ModuleContext<UserListener>, tokens: bool) -> HostResult<Self> {
            Ok(Self(context.handlers, tokens))
        }
    }

    fn user() -> UserData {
        UserData {
            uid: "u1".into(),
            email: None,
            display_name: None,
            photo_url: None,
            phone_number: None,
            email_verified: false,
            is_anonymous: true,
            provider_data: vec![],
            created_millis: Some(1_700_000_000_000),
            last_sign_in_millis: None,
        }
    }

    #[whisker::test]
    async fn a_listener_receives_users_until_its_registration_ends() {
        let host = set_host::<UserListener, Users>();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let users = seen.clone();
        let auth = Auth { _private: () };
        let registration = auth
            .on_id_token_changed(move |user| users.borrow_mut().push(user))
            .unwrap();
        assert!(host.alive()[0].1);
        host.alive()[0].0.on_change(None);
        host.alive()[0].0.on_change(Some(user()));
        settled().await;
        let signed_in = seen.borrow_mut().pop().unwrap().unwrap();
        assert_eq!(signed_in.uid, "u1");
        let created = signed_in.metadata.creation_time.unwrap();
        assert_eq!(created.seconds(), 1_700_000_000);
        assert_eq!(*seen.borrow(), [None]);

        drop(registration);
        settled().await;
        assert!(host.alive().is_empty());
    }

    #[whisker::test]
    async fn a_platform_without_firebase_reports_it() {
        let auth = Auth { _private: () };
        let error = auth.sign_in_anonymously().await.unwrap_err();
        assert_eq!(error.code, "unsupported-platform");
        let error = auth.on_auth_state_changed(|_| {}).unwrap_err();
        assert_eq!(error.code, "unsupported-platform");
    }

    #[test]
    fn error_names_of_the_sdks_use_web_codes() {
        for (name, code) in [
            ("ERROR_EMAIL_ALREADY_IN_USE", "email-already-in-use"),
            ("no-current-user", "no-current-user"),
        ] {
            let error = FirebaseError::from(NativeError {
                code: name.into(),
                message: "why".into(),
            });
            assert_eq!(error.to_string(), format!("auth/{code}: why"));
        }
    }
}
