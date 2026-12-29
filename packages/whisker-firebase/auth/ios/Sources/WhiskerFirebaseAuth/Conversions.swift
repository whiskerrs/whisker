import FirebaseAuth
import Foundation

extension CredentialData {
    func credential() throws -> AuthCredential {
        switch self {
        case .email(let email, let password):
            return EmailAuthProvider.credential(withEmail: email, password: password)
        case .phone(let verificationId, let smsCode):
            return PhoneAuthProvider.provider().credential(
                withVerificationID: verificationId, verificationCode: smsCode)
        case .verifiedPhone:
            throw incomplete("phone")
        case .tokens(let provider, let idToken, let accessToken, let rawNonce):
            guard let idToken else { throw incomplete(provider) }
            switch provider {
            case "google.com":
                guard let accessToken else { throw incomplete(provider) }
                return GoogleAuthProvider.credential(withIDToken: idToken, accessToken: accessToken)
            case "apple.com":
                return OAuthProvider.appleCredential(withIDToken: idToken, rawNonce: rawNonce, fullName: nil)
            default:
                return OAuthProvider.credential(
                    providerID: .custom(provider), idToken: idToken, accessToken: accessToken)
            }
        }
    }
}

private func incomplete(_ provider: String) -> NativeError {
    NativeError(code: "invalid-argument", message: "Incomplete \(provider) credential")
}

extension SignInData {
    init(_ result: AuthDataResult) {
        self.init(
            user: UserData(result.user),
            additionalUserInfo: result.additionalUserInfo.map {
                .init(isNewUser: $0.isNewUser, providerId: $0.providerID, username: $0.username)
            })
    }
}

extension UserData {
    init(_ user: User) {
        self.init(
            uid: user.uid, email: user.email, displayName: user.displayName,
            photoUrl: user.photoURL?.absoluteString, phoneNumber: user.phoneNumber,
            emailVerified: user.isEmailVerified, isAnonymous: user.isAnonymous,
            providerData: user.providerData.map {
                .init(
                    providerId: $0.providerID, uid: $0.uid, email: $0.email,
                    displayName: $0.displayName, photoUrl: $0.photoURL?.absoluteString,
                    phoneNumber: $0.phoneNumber)
            },
            createdMillis: millis(user.metadata.creationDate),
            lastSignInMillis: millis(user.metadata.lastSignInDate))
    }
}

private func millis(_ date: Date?) -> Int64? {
    date.map { Int64(($0.timeIntervalSince1970 * 1000).rounded()) }
}

func attempt<T>(_ body: () async throws -> T) async throws -> T {
    do { return try await body() } catch { throw nativeError(error) }
}

func nativeError(_ error: Error) -> NativeError {
    if let error = error as? NativeError { return error }
    let error = error as NSError
    let name = error.userInfo["FIRAuthErrorUserInfoNameKey"] as? String ?? "ERROR_INTERNAL_ERROR"
    var message = error.localizedDescription
    // An internal error's description only says to inspect the details; carry them.
    if name == "ERROR_INTERNAL_ERROR" {
        let responseKey = "FIRAuthErrorUserInfoDeserializedResponseKey"
        let underlying = error.userInfo[NSUnderlyingErrorKey] as? NSError
        let response = error.userInfo[responseKey] ?? underlying?.userInfo[responseKey]
        if let server = (response as? [String: Any])?["message"] as? String {
            message += " Server: \(server)"
        } else if let response {
            message += " Server: \(response)"
        } else if let underlying {
            message += " Underlying: \(underlying.domain) \(underlying.code)"
        }
    }
    return NativeError(code: name, message: message)
}
