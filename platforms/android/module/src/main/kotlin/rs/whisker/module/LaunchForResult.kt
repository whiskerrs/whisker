package rs.whisker.module

import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.contract.ActivityResultContract
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import java.util.UUID
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

/**
 * Opens the screen of [contract] and waits for its result.
 *
 * Throws [ModuleError.Host] when no `ComponentActivity` shows a Whisker view, and
 * [ModuleError.Detached] when Android ends the Activity before the result arrives. When the
 * caller stops waiting, the opened screen stays and its result is dropped.
 */
public suspend fun <I, O> ModuleContext.launchForResult(
    contract: ActivityResultContract<I, O>,
    input: I,
): O = withContext(Dispatchers.Main.immediate) {
    val activity = currentActivity as? ComponentActivity
        ?: throw ModuleError.Host("no ComponentActivity shows a Whisker view")
    activity.activityResultRegistry.launchForResult(activity.lifecycle, contract, input)
}

internal suspend fun <I, O> ActivityResultRegistry.launchForResult(
    lifecycle: Lifecycle,
    contract: ActivityResultContract<I, O>,
    input: I,
): O {
    if (lifecycle.currentState == Lifecycle.State.DESTROYED) throw ModuleError.Detached()
    var launcher: ActivityResultLauncher<I>? = null
    var ended: LifecycleEventObserver? = null
    try {
        return suspendCancellableCoroutine { waiting ->
            // Android restores results by key in a new process, where a counter would repeat one.
            launcher = register("whisker-${UUID.randomUUID()}", contract) {
                if (waiting.isActive) waiting.resume(it)
            }
            ended = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_DESTROY && waiting.isActive) {
                    waiting.resumeWithException(ModuleError.Detached())
                }
            }.also(lifecycle::addObserver)
            launcher?.launch(input)
        }
    } finally {
        ended?.let(lifecycle::removeObserver)
        launcher?.unregister()
    }
}
