package rs.whisker.modules.firebaseauth

import android.net.Uri
import com.google.android.gms.tasks.Task
import com.google.firebase.FirebaseException
import com.google.firebase.auth.AuthCredential
import com.google.firebase.auth.AuthResult
import com.google.firebase.auth.EmailAuthProvider
import com.google.firebase.auth.FirebaseAuth
import com.google.firebase.auth.FirebaseUser
import com.google.firebase.auth.GoogleAuthProvider
import com.google.firebase.auth.OAuthProvider
import com.google.firebase.auth.PhoneAuthCredential
import com.google.firebase.auth.PhoneAuthOptions
import com.google.firebase.auth.PhoneAuthProvider
import com.google.firebase.auth.UserProfileChangeRequest
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.CancellableContinuation
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext

class AuthClient(private val context: ModuleContext) : AuthClientSpec() {
    private val auth get() = FirebaseAuth.getInstance()

    override fun useEmulator(host: String, port: Int) = attempt { auth.useEmulator(host, port) }

    override fun currentUser(): UserData? = auth.currentUser?.toData()

    override suspend fun signInAnonymously(): SignInData = finish { auth.signInAnonymously() }.toData()

    override suspend fun signInWithEmail(email: String, password: String): SignInData =
        finish { auth.signInWithEmailAndPassword(email, password) }.toData()

    override suspend fun createUser(email: String, password: String): SignInData =
        finish { auth.createUserWithEmailAndPassword(email, password) }.toData()

    override suspend fun signInWithCustomToken(token: String): SignInData =
        finish { auth.signInWithCustomToken(token) }.toData()

    override suspend fun signInWithCredential(credential: CredentialData): SignInData =
        finish(credential) { auth.signInWithCredential(it) }

    override suspend fun verifyPhoneNumber(phoneNumber: String, resendToken: String?): PhoneResult {
        val activity = context.currentActivity
            ?: throw NativeError("missing-activity", "Phone verification needs a visible activity")
        val token = resendToken?.let {
            PhoneCodes.resendTokens[it] ?: throw NativeError(
                "invalid-resend-token", "The resend token is unknown or was replaced by a newer code",
            )
        }
        return suspendCancellableCoroutine { waiting ->
            attempt {
                val options = PhoneAuthOptions.newBuilder(auth)
                    .setPhoneNumber(phoneNumber)
                    .setTimeout(60L, TimeUnit.SECONDS)
                    .setActivity(activity)
                    .setCallbacks(PhoneCallbacks(waiting))
                token?.let(options::setForceResendingToken)
                PhoneAuthProvider.verifyPhoneNumber(options.build())
            }
        }
    }

    override fun setAppVerificationDisabled(disabled: Boolean) =
        attempt { auth.firebaseAuthSettings.setAppVerificationDisabledForTesting(disabled) }

    override suspend fun sendPasswordResetEmail(email: String) {
        finish { auth.sendPasswordResetEmail(email) }
    }

    override fun signOut() = auth.signOut()

    override suspend fun idToken(uid: String, forceRefresh: Boolean): String =
        finish { user(uid).getIdToken(forceRefresh) }.token
            ?: throw NativeError("internal-error", "Missing ID token")

    override suspend fun reload(uid: String): UserData {
        finish { user(uid).reload() }
        return signedIn().toData()
    }

    override suspend fun updateProfile(uid: String, displayName: TextChange, photoUrl: TextChange): UserData {
        val request = UserProfileChangeRequest.Builder()
        when (displayName) {
            TextChange.Keep -> {}
            TextChange.Clear -> request.setDisplayName(null)
            is TextChange.Set -> request.setDisplayName(displayName.value)
        }
        when (photoUrl) {
            TextChange.Keep -> {}
            TextChange.Clear -> request.setPhotoUri(null)
            is TextChange.Set -> request.setPhotoUri(Uri.parse(photoUrl.value))
        }
        finish { user(uid).updateProfile(request.build()) }
        return signedIn().toData()
    }

    override suspend fun updatePassword(uid: String, password: String) {
        finish { user(uid).updatePassword(password) }
    }

    override suspend fun verifyBeforeUpdateEmail(uid: String, email: String) {
        finish { user(uid).verifyBeforeUpdateEmail(email) }
    }

    override suspend fun sendEmailVerification(uid: String) {
        finish { user(uid).sendEmailVerification() }
    }

    override suspend fun deleteUser(uid: String) {
        finish { user(uid).delete() }
    }

    override suspend fun linkWithCredential(uid: String, credential: CredentialData): SignInData =
        finish(credential) { user(uid).linkWithCredential(it) }

    override suspend fun reauthenticateWithCredential(uid: String, credential: CredentialData): SignInData =
        finish(credential) { user(uid).reauthenticateAndRetrieveData(it) }

    override fun close() {}

    private fun signedIn(): FirebaseUser =
        auth.currentUser ?: throw NativeError("no-current-user", "No user is signed in")

    private fun user(uid: String): FirebaseUser {
        val user = signedIn()
        if (user.uid != uid) throw NativeError("user-mismatch", "A different user is signed in")
        return user
    }

    /** A verified phone credential is removed only on success, so a failed attempt can be retried. */
    private suspend fun finish(credential: CredentialData, start: (AuthCredential) -> Task<AuthResult>): SignInData =
        finish {
            start(credential.toCredential()).addOnSuccessListener {
                if (credential is CredentialData.VerifiedPhone) PhoneCodes.verified.remove(credential.handle)
            }
        }.toData()

    /** The result of `Task<Void>` is `null`. */
    private suspend fun <T> finish(start: () -> Task<T>): T {
        val task = attempt(start)
        return suspendCancellableCoroutine { waiting ->
            task.addOnCompleteListener {
                if (it.isSuccessful) waiting.resume(it.result)
                else waiting.resumeWithException(it.exception.toNativeError())
            }
        }
    }

    private inline fun <T> attempt(body: () -> T): T =
        try {
            body()
        } catch (error: Exception) {
            throw error.toNativeError()
        }
}

class UserListener(
    @Suppress("UNUSED_PARAMETER") context: ModuleContext,
    includeTokenChanges: Boolean,
) : UserListenerSpec() {
    private val auth = FirebaseAuth.getInstance()
    private val states = FirebaseAuth.AuthStateListener { onChange(it.currentUser?.toData()) }
    private val tokens = FirebaseAuth.IdTokenListener { onChange(it.currentUser?.toData()) }

    init {
        if (includeTokenChanges) auth.addIdTokenListener(tokens) else auth.addAuthStateListener(states)
    }

    override fun close() {
        auth.removeIdTokenListener(tokens)
        auth.removeAuthStateListener(states)
    }
}

/** What Rust refers to by a handle, for the life of the process. Only the latest of each works. */
private object PhoneCodes {
    val resendTokens = mutableMapOf<String, PhoneAuthProvider.ForceResendingToken>()
    val verified = mutableMapOf<String, PhoneAuthCredential>()

    fun <T> replace(all: MutableMap<String, T>, value: T): String {
        all.clear()
        return UUID.randomUUID().toString().also { all[it] = value }
    }
}

/** The SDK calls it on the main thread, also after the first result. */
private class PhoneCallbacks(
    private val waiting: CancellableContinuation<PhoneResult>,
) : PhoneAuthProvider.OnVerificationStateChangedCallbacks() {
    override fun onCodeSent(verificationId: String, token: PhoneAuthProvider.ForceResendingToken) {
        if (!waiting.isActive) return
        waiting.resume(PhoneResult.CodeSent(verificationId, PhoneCodes.replace(PhoneCodes.resendTokens, token)))
    }

    override fun onVerificationCompleted(credential: PhoneAuthCredential) {
        if (!waiting.isActive) return
        waiting.resume(PhoneResult.Verified(PhoneCodes.replace(PhoneCodes.verified, credential)))
    }

    override fun onVerificationFailed(error: FirebaseException) {
        if (waiting.isActive) waiting.resumeWithException(error.toNativeError())
    }
}

private fun CredentialData.toCredential(): AuthCredential = when (this) {
    is CredentialData.Email -> EmailAuthProvider.getCredential(email, password)
    is CredentialData.Phone -> PhoneAuthProvider.getCredential(verificationId, smsCode)
    is CredentialData.VerifiedPhone ->
        requireNotNull(PhoneCodes.verified[handle]) { "Unknown or already used phone credential" }
    is CredentialData.Tokens -> toCredential()
}

private fun CredentialData.Tokens.toCredential(): AuthCredential {
    if (provider == "google.com") return GoogleAuthProvider.getCredential(idToken, accessToken)
    val builder = OAuthProvider.newCredentialBuilder(provider)
    if (idToken != null && rawNonce != null) builder.setIdTokenWithRawNonce(idToken, rawNonce)
    else if (idToken != null) builder.setIdToken(idToken)
    if (accessToken != null) builder.setAccessToken(accessToken)
    return builder.build()
}
