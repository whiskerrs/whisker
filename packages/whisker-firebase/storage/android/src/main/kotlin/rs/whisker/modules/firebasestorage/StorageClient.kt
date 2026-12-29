package rs.whisker.modules.firebasestorage

import android.net.Uri
import com.google.android.gms.tasks.Task
import com.google.firebase.storage.FirebaseStorage
import com.google.firebase.storage.ListResult
import com.google.firebase.storage.StorageException
import com.google.firebase.storage.StorageMetadata
import com.google.firebase.storage.StorageReference
import java.io.File
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext

class StorageClient(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : StorageClientSpec() {
    private val root get() = FirebaseStorage.getInstance().reference

    override fun useEmulator(host: String, port: Int) =
        attempt { FirebaseStorage.getInstance().useEmulator(host, port) }

    override suspend fun putBytes(path: String, data: ByteArray, attributes: Attributes): ObjectInfo =
        finish { root.child(path).putBytes(data, attributes.toMetadata()) }.metadata.toInfo()

    override suspend fun putFile(path: String, file: String, attributes: Attributes): ObjectInfo =
        finish { root.child(path).putFile(Uri.fromFile(File(file)), attributes.toMetadata()) }.metadata.toInfo()

    override suspend fun getBytes(path: String, maxSize: Long): ByteArray =
        finish { root.child(path).getBytes(maxSize) }

    override suspend fun writeToFile(path: String, file: String) {
        finish { root.child(path).getFile(File(file)) }
    }

    override suspend fun downloadUrl(path: String): String = finish { root.child(path).downloadUrl }.toString()

    override suspend fun getMetadata(path: String): ObjectInfo = finish { root.child(path).metadata }.toInfo()

    override suspend fun updateMetadata(path: String, changes: Attributes): ObjectInfo =
        finish { root.child(path).updateMetadata(changes.toMetadata()) }.toInfo()

    override suspend fun delete(path: String) {
        finish { root.child(path).delete() }
    }

    override suspend fun listAll(path: String): Listing = finish { folder(path).listAll() }.toListing()

    override suspend fun list(path: String, maxResults: Int, pageToken: String?): Listing =
        finish {
            if (pageToken != null) folder(path).list(maxResults, pageToken) else folder(path).list(maxResults)
        }.toListing()

    override fun close() {}

    private fun folder(path: String): StorageReference = if (path.isEmpty()) root else root.child(path)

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

    private fun Exception?.toNativeError(): NativeError {
        val code = when (this) {
            is StorageException -> errorCode.toString()
            is IllegalArgumentException -> "invalid-argument"
            else -> UNKNOWN
        }
        return NativeError(code, this?.message ?: "Storage operation failed")
    }

    private fun Attributes.toMetadata(): StorageMetadata = StorageMetadata.Builder().also { builder ->
        contentType?.let(builder::setContentType)
        cacheControl?.let(builder::setCacheControl)
        contentDisposition?.let(builder::setContentDisposition)
        contentEncoding?.let(builder::setContentEncoding)
        contentLanguage?.let(builder::setContentLanguage)
        custom.forEach { (key, value) -> builder.setCustomMetadata(key, value) }
    }.build()

    private fun StorageMetadata?.toInfo(): ObjectInfo {
        if (this == null) throw NativeError(UNKNOWN, "Missing metadata")
        return ObjectInfo(
            bucket = bucket,
            fullPath = path,
            name = name,
            size = sizeBytes,
            generation = generation,
            md5Hash = md5Hash,
            createdMillis = creationTimeMillis,
            updatedMillis = updatedTimeMillis,
            attributes = Attributes(
                contentType = contentType,
                cacheControl = cacheControl,
                contentDisposition = contentDisposition,
                contentEncoding = contentEncoding,
                contentLanguage = contentLanguage,
                custom = customMetadataKeys.mapNotNull { key -> getCustomMetadata(key)?.let { key to it } }.toMap(),
            ),
        )
    }

    private fun ListResult.toListing() = Listing(
        items = items.map { it.path.trimStart('/') },
        prefixes = prefixes.map { it.path.trimStart('/') },
        nextPageToken = pageToken,
    )

    private companion object {
        const val UNKNOWN = "-13000"
    }
}
