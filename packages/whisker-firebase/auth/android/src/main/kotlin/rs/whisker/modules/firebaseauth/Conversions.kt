package rs.whisker.modules.firebaseauth

import com.google.firebase.FirebaseNetworkException
import com.google.firebase.FirebaseTooManyRequestsException
import com.google.firebase.auth.AuthResult
import com.google.firebase.auth.FirebaseAuthException
import com.google.firebase.auth.FirebaseUser

internal fun AuthResult.toData() = SignInData(
    user = user?.toData() ?: throw NativeError("internal-error", "Missing user"),
    additionalUserInfo = additionalUserInfo?.let {
        AdditionalUserInfo(isNewUser = it.isNewUser, providerId = it.providerId, username = it.username)
    },
)

internal fun FirebaseUser.toData() = UserData(
    uid = uid,
    email = email,
    displayName = displayName,
    photoUrl = photoUrl?.toString(),
    phoneNumber = phoneNumber,
    emailVerified = isEmailVerified,
    isAnonymous = isAnonymous,
    providerData = providerData.map {
        UserInfo(
            providerId = it.providerId,
            // The SDK returns a null uid for the phone provider despite its non-null annotation.
            uid = (it.uid as String?) ?: it.phoneNumber.orEmpty(),
            email = it.email,
            displayName = it.displayName,
            photoUrl = it.photoUrl?.toString(),
            phoneNumber = it.phoneNumber,
        )
    },
    createdMillis = metadata?.creationTimestamp,
    lastSignInMillis = metadata?.lastSignInTimestamp,
)

internal fun Exception?.toNativeError(): NativeError {
    if (this is NativeError) return this
    val code = when (this) {
        is FirebaseAuthException -> errorCode
        is FirebaseNetworkException -> "network-request-failed"
        is FirebaseTooManyRequestsException -> "too-many-requests"
        is IllegalArgumentException -> "invalid-argument"
        else -> "internal-error"
    }
    return NativeError(code, this?.message ?: "Authentication failed")
}
