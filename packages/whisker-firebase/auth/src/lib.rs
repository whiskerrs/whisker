//! Firebase Authentication for Whisker on Android and iOS (default app).
//!
//! ```ignore
//! use whisker_firebase::auth::{Auth, AuthCredential};
//!
//! let auth = Auth::instance()?;
//! let credential = auth.sign_in_with_email_and_password("ada@example.com", "secret").await?;
//! let token = credential.user.id_token(false).await?;
//!
//! // Inside a component: re-renders on sign-in/out.
//! let user = auth.user_signal();
//! ```
//!
//! Sign-in UIs for Google, Apple, and other providers are out of scope: obtain their
//! tokens with a native sign-in library and pass them to [`Auth::sign_in_with_credential`].
//!
//! Phone numbers sign in in two steps:
//!
//! ```ignore
//! use whisker_firebase::auth::{Auth, AuthCredential, PhoneVerification};
//!
//! let auth = Auth::instance()?;
//! let credential = match auth.verify_phone_number("+16505550101").await? {
//!     PhoneVerification::CodeSent { verification_id, .. } => {
//!         AuthCredential::phone(&verification_id, &code_typed_by_the_user)
//!     }
//!     PhoneVerification::Verified(credential) => credential,
//! };
//! auth.sign_in_with_credential(&credential).await?;
//! ```
// The CNG plugin runs on the host only, so the on-device library does not link `plist`.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod plugin;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use plugin::{WhiskerFirebaseAuth, WhiskerFirebaseAuthConfig};

mod native;

use native::{CredentialData, client};
use whisker::ReadSignal;
use whisker_firebase_core::__private::signal_from_listener;
use whisker_firebase_core::FirebaseApp;
pub use whisker_firebase_core::{FirebaseError, ListenerRegistration, Result, Timestamp};

const SERVICE: &str = "auth";

/// Firebase Authentication for the default app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Auth {
    _private: (),
}

impl Auth {
    /// Initialize the default Firebase app if needed and return its Auth instance.
    pub fn instance() -> Result<Self> {
        FirebaseApp::initialize()?;
        Ok(Self { _private: () })
    }

    /// Route Auth to the Auth emulator. Call it before any other Auth operation.
    pub fn use_emulator(&self, host: &str, port: u16) -> Result<()> {
        if port == 0 {
            return Err(FirebaseError::invalid_argument(
                SERVICE,
                "expected a nonzero port",
            ));
        }
        Ok(client()?.use_emulator(host, port.into())?)
    }

    /// The signed-in user, if any. Prefer [`on_auth_state_changed`](Self::on_auth_state_changed)
    /// or [`user_signal`](Self::user_signal) at startup, before the persisted session is restored.
    pub fn current_user(&self) -> Result<Option<User>> {
        Ok(client()?.current_user()?.map(User::from))
    }

    pub async fn sign_in_anonymously(&self) -> Result<UserCredential> {
        Ok(client()?.sign_in_anonymously().await?.into())
    }

    pub async fn sign_in_with_email_and_password(
        &self,
        email: &str,
        password: &str,
    ) -> Result<UserCredential> {
        Ok(client()?.sign_in_with_email(email, password).await?.into())
    }

    pub async fn create_user_with_email_and_password(
        &self,
        email: &str,
        password: &str,
    ) -> Result<UserCredential> {
        Ok(client()?.create_user(email, password).await?.into())
    }

    /// Sign in with a token minted by your server with the Admin SDK.
    pub async fn sign_in_with_custom_token(&self, token: &str) -> Result<UserCredential> {
        Ok(client()?.sign_in_with_custom_token(token).await?.into())
    }

    /// Sign in with a provider credential, e.g. tokens from Google or Apple sign-in.
    pub async fn sign_in_with_credential(
        &self,
        credential: &AuthCredential,
    ) -> Result<UserCredential> {
        let credential = credential.0.clone();
        Ok(client()?.sign_in_with_credential(credential).await?.into())
    }

    /// Send a verification code by SMS to a phone number in E.164 form, e.g. `+16505550101`.
    /// Android needs a visible activity; iOS may present a reCAPTCHA when APNs is unavailable.
    pub async fn verify_phone_number(&self, phone_number: &str) -> Result<PhoneVerification> {
        Ok(client()?
            .verify_phone_number(phone_number, None)
            .await?
            .into())
    }

    /// Send a new code to the same number with the token from [`PhoneVerification::CodeSent`].
    /// On Android, calling [`Auth::verify_phone_number`] again before the 60-second timeout
    /// sends no new SMS; this call forces one. Only the token from the latest `CodeSent`
    /// works: a failed resend keeps it, and a new `CodeSent` replaces it.
    pub async fn resend_phone_code(
        &self,
        phone_number: &str,
        resend: &ResendToken,
    ) -> Result<PhoneVerification> {
        let result = client()?
            .verify_phone_number(phone_number, resend.0.as_deref())
            .await?;
        Ok(result.into())
    }

    /// Skip app verification (APNs, reCAPTCHA, Play Integrity) so the test phone numbers
    /// configured in the Firebase console work on simulators and emulators. Never ship it enabled.
    pub fn set_app_verification_disabled_for_testing(&self, disabled: bool) -> Result<()> {
        Ok(client()?.set_app_verification_disabled(disabled)?)
    }

    pub async fn send_password_reset_email(&self, email: &str) -> Result<()> {
        Ok(client()?.send_password_reset_email(email).await?)
    }

    pub fn sign_out(&self) -> Result<()> {
        Ok(client()?.sign_out()?)
    }

    /// Called with the current user immediately, then on every sign-in and sign-out.
    pub fn on_auth_state_changed(
        &self,
        callback: impl Fn(Option<User>) + 'static,
    ) -> Result<ListenerRegistration> {
        native::listen_user(false, callback)
    }

    /// Like [`on_auth_state_changed`](Self::on_auth_state_changed), plus ID token refreshes.
    pub fn on_id_token_changed(
        &self,
        callback: impl Fn(Option<User>) + 'static,
    ) -> Result<ListenerRegistration> {
        native::listen_user(true, callback)
    }

    /// The signed-in user as a signal, updated on sign-in and sign-out.
    /// Call inside a component: the listener stops when the component is disposed.
    pub fn user_signal(&self) -> ReadSignal<Option<User>> {
        let this = *self;
        signal_from_listener(
            self.current_user().ok().flatten(),
            move |set| this.on_auth_state_changed(set),
            |_| None,
        )
    }
}

/// A provider credential for [`Auth::sign_in_with_credential`] and account linking.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthCredential(CredentialData);

impl std::fmt::Debug for AuthCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthCredential")
            .field("provider_id", &self.provider_id())
            .finish_non_exhaustive()
    }
}

impl AuthCredential {
    /// Email and password, e.g. for reauthentication or linking an anonymous account.
    pub fn email(email: &str, password: &str) -> Self {
        Self(CredentialData::Email {
            email: email.into(),
            password: password.into(),
        })
    }

    /// Tokens from Google Sign-In. iOS requires both tokens.
    pub fn google(id_token: &str, access_token: Option<&str>) -> Self {
        Self::oauth("google.com", Some(id_token), access_token)
    }

    /// Sign in with Apple. `raw_nonce` is the unhashed nonce used for the request.
    pub fn apple(id_token: &str, raw_nonce: Option<&str>) -> Self {
        Self(CredentialData::Tokens {
            provider: "apple.com".into(),
            id_token: Some(id_token.into()),
            access_token: None,
            raw_nonce: raw_nonce.map(Into::into),
        })
    }

    /// The verification ID from [`PhoneVerification::CodeSent`] and the code from the SMS.
    pub fn phone(verification_id: &str, sms_code: &str) -> Self {
        Self(CredentialData::Phone {
            verification_id: verification_id.into(),
            sms_code: sms_code.into(),
        })
    }

    /// Another OAuth/OIDC provider configured in the Firebase console, e.g. `microsoft.com`.
    pub fn oauth(provider_id: &str, id_token: Option<&str>, access_token: Option<&str>) -> Self {
        Self(CredentialData::Tokens {
            provider: provider_id.into(),
            id_token: id_token.map(Into::into),
            access_token: access_token.map(Into::into),
            raw_nonce: None,
        })
    }

    pub fn provider_id(&self) -> &str {
        match &self.0 {
            CredentialData::Email { .. } => "password",
            CredentialData::Phone { .. } | CredentialData::VerifiedPhone { .. } => "phone",
            CredentialData::Tokens { provider, .. } => provider,
        }
    }
}

/// The result of [`Auth::verify_phone_number`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PhoneVerification {
    /// The SMS was sent; pass this ID and the code to [`AuthCredential::phone`].
    /// Pass `resend` to [`Auth::resend_phone_code`] for a new code.
    CodeSent {
        verification_id: String,
        resend: ResendToken,
    },
    /// Android verified the number without a code, by instant verification or by SMS
    /// auto-retrieval before `CodeSent`. A code auto-retrieved after `CodeSent` is dropped, so
    /// keep the manual code entry. The credential works until a call with it succeeds, and only
    /// in this app process.
    Verified(AuthCredential),
}

/// Sends a new code with [`Auth::resend_phone_code`]. On Android it holds the SDK's
/// `ForceResendingToken`, valid until the next `CodeSent` and in this app process only.
/// iOS has no such token, so there a resend is a new verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResendToken(Option<String>);

/// Profile information from one sign-in provider linked to a user.
#[whisker::data]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UserInfo {
    pub provider_id: String,
    pub uid: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub photo_url: Option<String>,
    pub phone_number: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UserMetadata {
    pub creation_time: Option<Timestamp>,
    pub last_sign_in_time: Option<Timestamp>,
}

/// A signed-in user at the time it was read. Methods act on the SDK's current user and
/// fail with `no-current-user` or `user-mismatch` if a different user is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct User {
    pub uid: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub photo_url: Option<String>,
    pub phone_number: Option<String>,
    pub email_verified: bool,
    pub is_anonymous: bool,
    pub provider_data: Vec<UserInfo>,
    pub metadata: UserMetadata,
}

/// The result of signing in, creating an account, or linking a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UserCredential {
    pub user: User,
    pub additional_user_info: Option<AdditionalUserInfo>,
}

#[whisker::data]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdditionalUserInfo {
    pub is_new_user: bool,
    pub provider_id: Option<String>,
    pub username: Option<String>,
}

/// Changes for [`User::update_profile`]. Unset fields are left unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileUpdate {
    display_name: Option<Option<String>>,
    photo_url: Option<Option<String>>,
}

impl ProfileUpdate {
    pub fn new() -> Self {
        Self::default()
    }

    /// `None` clears the display name.
    pub fn display_name(mut self, name: Option<&str>) -> Self {
        self.display_name = Some(name.map(Into::into));
        self
    }

    /// `None` clears the photo URL.
    pub fn photo_url(mut self, url: Option<&str>) -> Self {
        self.photo_url = Some(url.map(Into::into));
        self
    }
}

impl User {
    /// A Firebase ID token for your backend; cached until it nears expiry unless forced.
    pub async fn id_token(&self, force_refresh: bool) -> Result<String> {
        Ok(client()?.id_token(&self.uid, force_refresh).await?)
    }

    /// Fetch the latest profile from the server.
    pub async fn reload(&self) -> Result<User> {
        Ok(client()?.reload(&self.uid).await?.into())
    }

    /// Returns the updated user.
    pub async fn update_profile(&self, update: &ProfileUpdate) -> Result<User> {
        let name = (&update.display_name).into();
        let photo_url = (&update.photo_url).into();
        Ok(client()?
            .update_profile(&self.uid, name, photo_url)
            .await?
            .into())
    }

    /// May fail with `requires-recent-login`; reauthenticate and retry.
    pub async fn update_password(&self, password: &str) -> Result<()> {
        Ok(client()?.update_password(&self.uid, password).await?)
    }

    /// Send a verification link; the email changes once the user follows it.
    pub async fn verify_before_update_email(&self, email: &str) -> Result<()> {
        Ok(client()?
            .verify_before_update_email(&self.uid, email)
            .await?)
    }

    pub async fn send_email_verification(&self) -> Result<()> {
        Ok(client()?.send_email_verification(&self.uid).await?)
    }

    /// Delete the account and sign out. May fail with `requires-recent-login`.
    pub async fn delete(&self) -> Result<()> {
        Ok(client()?.delete_user(&self.uid).await?)
    }

    /// Attach another sign-in method, e.g. upgrade an anonymous account to email/password.
    pub async fn link_with_credential(
        &self,
        credential: &AuthCredential,
    ) -> Result<UserCredential> {
        let credential = credential.0.clone();
        let result = client()?
            .link_with_credential(&self.uid, credential)
            .await?;
        Ok(result.into())
    }

    pub async fn reauthenticate_with_credential(
        &self,
        credential: &AuthCredential,
    ) -> Result<UserCredential> {
        let credential = credential.0.clone();
        let result = client()?
            .reauthenticate_with_credential(&self.uid, credential)
            .await?;
        Ok(result.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_do_not_print_their_secrets() {
        for (credential, provider) in [
            (AuthCredential::email("a@b.c", "secret"), "password"),
            (AuthCredential::google("secret", None), "google.com"),
            (AuthCredential::apple("secret", Some("secret")), "apple.com"),
            (AuthCredential::phone("secret", "secret"), "phone"),
            (
                AuthCredential::oauth("microsoft.com", None, Some("secret")),
                "microsoft.com",
            ),
        ] {
            assert_eq!(credential.provider_id(), provider);
            assert!(!format!("{credential:?}").contains("secret"));
        }
    }
}
