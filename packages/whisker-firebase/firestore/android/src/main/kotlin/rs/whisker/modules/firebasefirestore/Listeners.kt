package rs.whisker.modules.firebasefirestore

import com.google.firebase.firestore.FirebaseFirestore
import com.google.firebase.firestore.MetadataChanges
import rs.whisker.module.ModuleContext

class DocumentListener(
    @Suppress("UNUSED_PARAMETER") context: ModuleContext,
    path: String,
    includeMetadataChanges: Boolean,
) : DocumentListenerSpec() {
    private val registration = attempt {
        val database = FirebaseFirestore.getInstance()
        database.document(path).addSnapshotListener(metadataChanges(includeMetadataChanges)) { snapshot, error ->
            deliver(snapshot, error, ::onError) { onChange(it.toData(database)) }
        }
    }

    override fun close() = registration.remove()
}

class QueryListener(
    @Suppress("UNUSED_PARAMETER") context: ModuleContext,
    query: QuerySpec,
    includeMetadataChanges: Boolean,
) : QueryListenerSpec() {
    private val registration = attempt {
        val database = FirebaseFirestore.getInstance()
        query.build(database).addSnapshotListener(metadataChanges(includeMetadataChanges)) { snapshot, error ->
            deliver(snapshot, error, ::onError) { onChange(it.toData(database)) }
        }
    }

    override fun close() = registration.remove()
}

private fun metadataChanges(include: Boolean) =
    if (include) MetadataChanges.INCLUDE else MetadataChanges.EXCLUDE

private fun <T : Any> deliver(snapshot: T?, error: Exception?, fail: (NativeError) -> Unit, change: (T) -> Unit) {
    if (snapshot == null) return fail(error.toNativeError())
    try {
        converted { change(snapshot) }
    } catch (error: NativeError) {
        fail(error)
    }
}
