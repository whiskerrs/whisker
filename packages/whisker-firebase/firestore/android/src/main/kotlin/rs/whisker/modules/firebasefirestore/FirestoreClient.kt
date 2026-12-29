package rs.whisker.modules.firebasefirestore

import com.google.android.gms.tasks.Task
import com.google.firebase.firestore.AggregateSource
import com.google.firebase.firestore.FirebaseFirestore
import com.google.firebase.firestore.SetOptions
import com.google.firebase.firestore.Source
import com.google.firebase.firestore.WriteBatch
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext

class FirestoreClient(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : FirestoreClientSpec() {
    private val database get() = FirebaseFirestore.getInstance()

    override fun useEmulator(host: String, port: Int) = attempt { database.useEmulator(host, port) }

    override fun newDocumentId(collection: String): String =
        attempt { database.collection(collection).document().id }

    override suspend fun getDocument(path: String, source: ReadFrom): DocumentData {
        val document = finish { database.document(path).get(source.toSource()) }
        return converted { document.toData(database) }
    }

    override suspend fun getQuery(query: QuerySpec, source: ReadFrom): QueryData {
        val results = finish { query.build(database).get(source.toSource()) }
        return converted { results.toData(database) }
    }

    override suspend fun count(query: QuerySpec): Long =
        finish { query.build(database).count().get(AggregateSource.SERVER) }.count

    override suspend fun commit(writes: List<WriteOp>) {
        finish {
            val batch = database.batch()
            for (write in writes) batch.add(write)
            batch.commit()
        }
    }

    override fun close() {}

    private suspend fun <T> finish(start: () -> Task<T>): T {
        val task = attempt(start)
        return suspendCancellableCoroutine { waiting ->
            task.addOnCompleteListener {
                if (it.isSuccessful) waiting.resume(it.result)
                else waiting.resumeWithException(it.exception.toNativeError())
            }
        }
    }

    private fun ReadFrom.toSource() = when (this) {
        ReadFrom.ServerOrCache -> Source.DEFAULT
        ReadFrom.Server -> Source.SERVER
        ReadFrom.Cache -> Source.CACHE
    }

    private fun WriteBatch.add(write: WriteOp) {
        when (write) {
            is WriteOp.Set -> {
                val document = database.document(write.path)
                val data = write.data.toFields(database)
                when (val merge = write.merge) {
                    Merge.Overwrite -> set(document, data)
                    Merge.All -> set(document, data, SetOptions.merge())
                    is Merge.Fields -> set(document, data, SetOptions.mergeFields(merge.value))
                }
            }
            is WriteOp.Update -> {
                @Suppress("UNCHECKED_CAST")
                update(database.document(write.path), write.data.toFields(database) as Map<String, Any>)
            }
            is WriteOp.Delete -> delete(database.document(write.path))
        }
    }
}
