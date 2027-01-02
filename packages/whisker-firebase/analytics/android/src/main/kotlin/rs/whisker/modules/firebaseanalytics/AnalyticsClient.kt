package rs.whisker.modules.firebaseanalytics

import android.os.Bundle
import com.google.firebase.FirebaseApp
import com.google.firebase.analytics.FirebaseAnalytics
import com.google.firebase.analytics.FirebaseAnalytics.ConsentStatus
import com.google.firebase.analytics.FirebaseAnalytics.ConsentType
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext

class AnalyticsClient(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : AnalyticsClientSpec() {
    private val analytics get() = FirebaseAnalytics.getInstance(FirebaseApp.getInstance().applicationContext)

    override fun logEvent(name: String, params: Map<String, EventValue>) =
        attempt { analytics.logEvent(name, eventBundle(params)) }

    override fun setUserId(id: String?) = attempt { analytics.setUserId(id) }

    override fun setUserProperty(name: String, value: String?) = attempt { analytics.setUserProperty(name, value) }

    override fun setCollectionEnabled(enabled: Boolean) =
        attempt { analytics.setAnalyticsCollectionEnabled(enabled) }

    override fun setDefaultEventParameters(params: Map<String, EventValue>) =
        attempt { analytics.setDefaultEventParameters(if (params.isEmpty()) null else eventBundle(params)) }

    override fun resetAnalyticsData() = attempt { analytics.resetAnalyticsData() }

    override suspend fun appInstanceId(): String? {
        val task = attempt { analytics.appInstanceId }
        return suspendCancellableCoroutine { waiting ->
            task.addOnCompleteListener {
                if (it.isSuccessful) waiting.resume(it.result)
                else waiting.resumeWithException(it.exception.toNativeError())
            }
        }
    }

    override fun setConsent(consent: Consent) = attempt {
        val changes = mapOf(
            ConsentType.ANALYTICS_STORAGE to consent.analyticsStorage,
            ConsentType.AD_STORAGE to consent.adStorage,
            ConsentType.AD_USER_DATA to consent.adUserData,
            ConsentType.AD_PERSONALIZATION to consent.adPersonalization,
        )
        analytics.setConsent(
            buildMap {
                for ((type, granted) in changes) {
                    if (granted != null) put(type, if (granted) ConsentStatus.GRANTED else ConsentStatus.DENIED)
                }
            },
        )
    }

    override fun setSessionTimeout(millis: Long) = attempt { analytics.setSessionTimeoutDuration(millis) }

    override fun close() {}

    private fun eventBundle(params: Map<String, EventValue>) = Bundle().apply {
        for ((key, value) in params) {
            when (value) {
                is EventValue.Text -> putString(key, value.value)
                is EventValue.Integer -> putLong(key, value.value)
                is EventValue.Double -> putDouble(key, value.value)
                is EventValue.Items -> putParcelableArray(key, value.value.map(::itemBundle).toTypedArray())
            }
        }
    }

    private fun itemBundle(params: Map<String, ItemValue>) = Bundle().apply {
        for ((key, value) in params) {
            when (value) {
                is ItemValue.Text -> putString(key, value.value)
                is ItemValue.Integer -> putLong(key, value.value)
                is ItemValue.Double -> putDouble(key, value.value)
            }
        }
    }

    private inline fun <T> attempt(body: () -> T): T =
        try {
            body()
        } catch (error: Exception) {
            throw error.toNativeError()
        }

    private fun Exception?.toNativeError(): NativeError {
        val code = when (this) {
            is IllegalArgumentException -> "invalid-argument"
            is IllegalStateException -> "app-not-configured"
            else -> "unknown"
        }
        return NativeError(code, this?.message ?: "Analytics operation failed")
    }
}
