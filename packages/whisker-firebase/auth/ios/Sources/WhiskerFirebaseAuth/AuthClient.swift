import FirebaseAuth
import Foundation
import WhiskerModule

final class AuthClient: AuthClientSpec {
    init(context: ModuleContext) {}

    private var auth: Auth { Auth.auth() }

    func useEmulator(_ host: String, _ port: Int32) { auth.useEmulator(withHost: host, port: Int(port)) }

    func currentUser() -> UserData? { auth.currentUser.map(UserData.init) }

    func signInAnonymously() async throws -> SignInData {
        try await attempt { SignInData(try await auth.signInAnonymously()) }
    }

    func signInWithEmail(_ email: String, _ password: String) async throws -> SignInData {
        try await attempt { SignInData(try await auth.signIn(withEmail: email, password: password)) }
    }

    func createUser(_ email: String, _ password: String) async throws -> SignInData {
        try await attempt { SignInData(try await auth.createUser(withEmail: email, password: password)) }
    }

    func signInWithCustomToken(_ token: String) async throws -> SignInData {
        try await attempt { SignInData(try await auth.signIn(withCustomToken: token)) }
    }

    func signInWithCredential(_ credential: CredentialData) async throws -> SignInData {
        try await attempt { SignInData(try await auth.signIn(with: credential.credential())) }
    }

    func verifyPhoneNumber(_ phoneNumber: String, _ resendToken: String?) async throws -> PhoneResult {
        // Waits for Auth's phone setup on its work queue; verifying earlier fails with
        // notification-not-forwarded.
        _ = auth.currentUser
        let id = try await attempt {
            try await PhoneAuthProvider.provider().verifyPhoneNumber(phoneNumber, uiDelegate: nil)
        }
        return .codeSent(verificationId: id, resendToken: nil)
    }

    func setAppVerificationDisabled(_ disabled: Bool) {
        auth.settings?.isAppVerificationDisabledForTesting = disabled
    }

    func sendPasswordResetEmail(_ email: String) async throws {
        try await attempt { try await auth.sendPasswordReset(withEmail: email) }
    }

    func signOut() throws {
        do { try auth.signOut() } catch { throw nativeError(error) }
    }

    func idToken(_ uid: String, _ forceRefresh: Bool) async throws -> String {
        try await attempt { try await user(uid).getIDToken(forcingRefresh: forceRefresh) }
    }

    func reload(_ uid: String) async throws -> UserData {
        try await attempt { try await user(uid).reload() }
        return UserData(try signedIn())
    }

    func updateProfile(
        _ uid: String, _ displayName: TextChange, _ photoUrl: TextChange
    ) async throws -> UserData {
        let request = try user(uid).createProfileChangeRequest()
        switch displayName {
        case .keep: break
        case .clear: request.displayName = nil
        case .set(let name): request.displayName = name
        }
        switch photoUrl {
        case .keep: break
        case .clear: request.photoURL = nil
        case .set(let url): request.photoURL = URL(string: url)
        }
        try await attempt { try await commit(request) }
        return UserData(try signedIn())
    }

    func updatePassword(_ uid: String, _ password: String) async throws {
        try await attempt { try await user(uid).updatePassword(to: password) }
    }

    func verifyBeforeUpdateEmail(_ uid: String, _ email: String) async throws {
        try await attempt { try await user(uid).sendEmailVerification(beforeUpdatingEmail: email) }
    }

    func sendEmailVerification(_ uid: String) async throws {
        try await attempt { try await user(uid).sendEmailVerification() }
    }

    func deleteUser(_ uid: String) async throws {
        try await attempt { try await user(uid).delete() }
    }

    func linkWithCredential(_ uid: String, _ credential: CredentialData) async throws -> SignInData {
        try await attempt { SignInData(try await user(uid).link(with: credential.credential())) }
    }

    func reauthenticateWithCredential(
        _ uid: String, _ credential: CredentialData
    ) async throws -> SignInData {
        try await attempt { SignInData(try await user(uid).reauthenticate(with: credential.credential())) }
    }

    func close() {}

    private func signedIn() throws -> User {
        guard let user = auth.currentUser else {
            throw NativeError(code: "no-current-user", message: "No user is signed in")
        }
        return user
    }

    private func user(_ uid: String) throws -> User {
        let user = try signedIn()
        guard user.uid == uid else {
            throw NativeError(code: "user-mismatch", message: "A different user is signed in")
        }
        return user
    }

    /// The SDK reports a keychain error and then success, which its own `async` version cannot take.
    private func commit(_ request: UserProfileChangeRequest) async throws {
        try await withCheckedThrowingContinuation { (waiting: CheckedContinuation<Void, Error>) in
            var unanswered: CheckedContinuation<Void, Error>? = waiting
            request.commitChanges { error in
                if let error { unanswered?.resume(throwing: error) } else { unanswered?.resume() }
                unanswered = nil
            }
        }
    }
}

final class UserListener: UserListenerSpec {
    private var stop = {}

    init(context: ModuleContext, includeTokenChanges: Bool) {
        super.init()
        let auth = Auth.auth()
        let change: (Auth, User?) -> Void = { [weak self] _, user in
            self?.onChange(user.map(UserData.init))
        }
        if includeTokenChanges {
            let handle = auth.addIDTokenDidChangeListener(change)
            stop = { auth.removeIDTokenDidChangeListener(handle) }
        } else {
            let handle = auth.addStateDidChangeListener(change)
            stop = { auth.removeStateDidChangeListener(handle) }
        }
    }

    func close() { stop() }
}
