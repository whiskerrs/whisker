package rs.whisker.modules.firebasefirestore

import com.google.firebase.Timestamp
import com.google.firebase.firestore.Blob
import com.google.firebase.firestore.DocumentChange
import com.google.firebase.firestore.DocumentReference
import com.google.firebase.firestore.DocumentSnapshot
import com.google.firebase.firestore.FieldValue
import com.google.firebase.firestore.FirebaseFirestore
import com.google.firebase.firestore.FirebaseFirestoreException
import com.google.firebase.firestore.GeoPoint
import com.google.firebase.firestore.Query
import com.google.firebase.firestore.QuerySnapshot
import java.util.Locale

internal inline fun <T> attempt(body: () -> T): T =
    try {
        body()
    } catch (error: Exception) {
        throw error.toNativeError()
    }

/** For values that the SDK gave, so the caller did not pass an invalid argument. */
internal inline fun <T> converted(body: () -> T): T =
    try {
        body()
    } catch (error: Exception) {
        throw error.toNativeError("unsupported-value")
    }

internal fun Exception?.toNativeError(otherwise: String = "invalid-argument"): NativeError {
    val code = when (this) {
        is FirebaseFirestoreException -> code.name.lowercase(Locale.ROOT).replace('_', '-')
        is IllegalStateException -> "failed-precondition"
        else -> otherwise
    }
    return NativeError(code, this?.message ?: "Firestore operation failed")
}

internal fun DocumentSnapshot.toData(database: FirebaseFirestore) = DocumentData(
    path = reference.path,
    fields = data?.mapValues { it.value.toFieldData(database) },
    fromCache = metadata.isFromCache,
    hasPendingWrites = metadata.hasPendingWrites(),
)

internal fun QuerySnapshot.toData(database: FirebaseFirestore) = QueryData(
    documents = documents.map { it.toData(database) },
    changes = documentChanges.map { change ->
        ChangeData(
            kind = when (change.type) {
                DocumentChange.Type.ADDED -> ChangeKind.Added
                DocumentChange.Type.MODIFIED -> ChangeKind.Modified
                DocumentChange.Type.REMOVED -> ChangeKind.Removed
            },
            oldIndex = change.oldIndex.takeIf { it >= 0 },
            newIndex = change.newIndex.takeIf { it >= 0 },
            document = change.document.toData(database),
        )
    },
    fromCache = metadata.isFromCache,
    hasPendingWrites = metadata.hasPendingWrites(),
)

private fun Any?.toFieldData(database: FirebaseFirestore): FieldData = when (this) {
    null -> FieldData.Null
    is Boolean -> FieldData.Bool(this)
    is Long -> FieldData.Integer(this)
    is Double -> FieldData.Double(this)
    is String -> FieldData.String(this)
    is Blob -> FieldData.Bytes(toBytes())
    is Timestamp -> FieldData.Timestamp(seconds, nanoseconds)
    is GeoPoint -> FieldData.GeoPoint(latitude, longitude)
    is DocumentReference -> {
        require(firestore === database) { "Cross-database references are unsupported" }
        FieldData.Reference(path)
    }
    is List<*> -> FieldData.Array(map { it.toFieldData(database) })
    is Map<*, *> -> FieldData.Map(entries.associate { (key, value) -> key as String to value.toFieldData(database) })
    else -> throw IllegalArgumentException("Unsupported Firestore value: ${javaClass.name}")
}

internal fun Map<String, FieldData>.toFields(database: FirebaseFirestore): Map<String, Any?> =
    mapValues { it.value.toValue(database) }

private fun List<FieldData>.toValues(database: FirebaseFirestore): List<Any?> = map { it.toValue(database) }

private fun FieldData.toValue(database: FirebaseFirestore): Any? = when (this) {
    FieldData.Null -> null
    is FieldData.Bool -> value
    is FieldData.Integer -> value
    is FieldData.Double -> value
    is FieldData.String -> value
    is FieldData.Bytes -> Blob.fromBytes(value)
    is FieldData.Timestamp -> Timestamp(seconds, nanoseconds)
    is FieldData.GeoPoint -> GeoPoint(latitude, longitude)
    is FieldData.Reference -> database.document(value)
    is FieldData.Array -> value.toValues(database)
    is FieldData.Map -> value.toFields(database)
    FieldData.ServerTimestamp -> FieldValue.serverTimestamp()
    FieldData.Delete -> FieldValue.delete()
    is FieldData.IncrementInteger -> FieldValue.increment(value)
    is FieldData.IncrementDouble -> FieldValue.increment(value)
    is FieldData.ArrayUnion -> FieldValue.arrayUnion(*value.toValues(database).toTypedArray())
    is FieldData.ArrayRemove -> FieldValue.arrayRemove(*value.toValues(database).toTypedArray())
}

internal fun QuerySpec.build(database: FirebaseFirestore): Query {
    var query = if (isGroup) database.collectionGroup(collection) else database.collection(collection)
    for (filter in filters) query = query.where(filter, database)
    for (order in orderBy) {
        val direction = if (order.descending) Query.Direction.DESCENDING else Query.Direction.ASCENDING
        query = query.orderBy(order.field, direction)
    }
    limit?.let { query = if (it.fromEnd) query.limitToLast(it.count) else query.limit(it.count) }
    start?.let {
        val values = it.values.toValues(database).toTypedArray()
        query = if (it.inclusive) query.startAt(*values) else query.startAfter(*values)
    }
    end?.let {
        val values = it.values.toValues(database).toTypedArray()
        query = if (it.inclusive) query.endAt(*values) else query.endBefore(*values)
    }
    return query
}

private fun Query.where(filter: FilterSpec, database: FirebaseFirestore): Query {
    val (field, value) = filter.field to filter.value.toValue(database)
    val some = { requireNotNull(value) { "The filter needs a value" } }
    val list = { requireNotNull(value as? List<*>) { "The filter needs an array" } }
    return when (filter.comparison) {
        Comparison.Equal -> whereEqualTo(field, value)
        Comparison.NotEqual -> whereNotEqualTo(field, value)
        Comparison.LessThan -> whereLessThan(field, some())
        Comparison.LessThanOrEqual -> whereLessThanOrEqualTo(field, some())
        Comparison.GreaterThan -> whereGreaterThan(field, some())
        Comparison.GreaterThanOrEqual -> whereGreaterThanOrEqualTo(field, some())
        Comparison.ArrayContains -> whereArrayContains(field, some())
        Comparison.ArrayContainsAny -> whereArrayContainsAny(field, list())
        Comparison.In -> whereIn(field, list())
        Comparison.NotIn -> whereNotIn(field, list())
    }
}
