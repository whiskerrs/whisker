import CoreFoundation
import FirebaseFirestore
import Foundation
import WhiskerModule

func attempt<T>(_ body: () async throws -> T) async throws -> T {
    do { return try await body() } catch { throw nativeError(error) }
}

/// For values that the SDK gave, so the caller did not pass an invalid argument.
func converted<T>(_ body: () throws -> T) throws -> T {
    do { return try body() } catch {
        throw NativeError(code: "unsupported-value", message: error.localizedDescription)
    }
}

func nativeError(_ error: Error?) -> NativeError {
    guard let error else { return NativeError(code: "invalid-response", message: "Missing snapshot") }
    if let error = error as? NativeError { return error }
    let codes = [
        1: "cancelled", 2: "unknown", 3: "invalid-argument", 4: "deadline-exceeded",
        5: "not-found", 6: "already-exists", 7: "permission-denied", 8: "resource-exhausted",
        9: "failed-precondition", 10: "aborted", 11: "out-of-range", 12: "unimplemented",
        13: "internal", 14: "unavailable", 15: "data-loss", 16: "unauthenticated",
    ]
    let known = error as NSError
    let code = known.domain == FirestoreErrorDomain ? codes[known.code] : nil
    return NativeError(code: code ?? "unknown", message: known.localizedDescription)
}

private struct Unsupported: LocalizedError {
    var errorDescription: String?

    init(_ description: String) { errorDescription = description }
}

extension DocumentSnapshot {
    func data(_ database: Firestore) throws -> DocumentData {
        DocumentData(
            path: reference.path,
            fields: try data()?.mapValues { try fieldData($0, database) },
            fromCache: metadata.isFromCache,
            hasPendingWrites: metadata.hasPendingWrites)
    }
}

extension QuerySnapshot {
    func data(_ database: Firestore) throws -> QueryData {
        QueryData(
            documents: try documents.map { try $0.data(database) },
            changes: try documentChanges.map { try $0.data(database) },
            fromCache: metadata.isFromCache,
            hasPendingWrites: metadata.hasPendingWrites)
    }
}

private extension DocumentChange {
    func data(_ database: Firestore) throws -> ChangeData {
        let kind: ChangeKind
        switch type {
        case .added: kind = .added
        case .modified: kind = .modified
        case .removed: kind = .removed
        @unknown default: throw Unsupported("Unknown document change type")
        }
        let index = { (value: UInt) in value == UInt(NSNotFound) ? nil : Int32(value) }
        return ChangeData(
            kind: kind, oldIndex: index(oldIndex), newIndex: index(newIndex),
            document: try document.data(database))
    }
}

private func fieldData(_ value: Any, _ database: Firestore) throws -> FieldData {
    switch value {
    case is NSNull: return .null
    case let value as NSNumber:
        if CFGetTypeID(value) == CFBooleanGetTypeID() { return .bool(value.boolValue) }
        return CFNumberIsFloatType(value) ? .double(value.doubleValue) : .integer(value.int64Value)
    case let value as String: return .string(value)
    case let value as Data: return .bytes(value)
    case let value as Timestamp:
        return .timestamp(seconds: value.seconds, nanoseconds: value.nanoseconds)
    case let value as GeoPoint:
        return .geoPoint(latitude: value.latitude, longitude: value.longitude)
    case let value as DocumentReference:
        guard value.firestore === database else {
            throw Unsupported("Cross-database references are unsupported")
        }
        return .reference(value.path)
    case let value as [Any]: return .array(try value.map { try fieldData($0, database) })
    case let value as [String: Any]:
        return .map(try value.mapValues { try fieldData($0, database) })
    default: throw Unsupported("Unsupported Firestore value: \(type(of: value))")
    }
}

extension [String: FieldData] {
    func values(_ database: Firestore) -> [String: Any] { mapValues { $0.value(database) } }
}

private extension [FieldData] {
    func values(_ database: Firestore) -> [Any] { map { $0.value(database) } }
}

private extension FieldData {
    func value(_ database: Firestore) -> Any {
        switch self {
        case .null: return NSNull()
        case .bool(let value): return value
        case .integer(let value): return value
        case .double(let value): return value
        case .string(let value): return value
        case .bytes(let value): return value
        case .timestamp(let seconds, let nanoseconds):
            return Timestamp(seconds: seconds, nanoseconds: nanoseconds)
        case .geoPoint(let latitude, let longitude):
            return GeoPoint(latitude: latitude, longitude: longitude)
        case .reference(let path): return database.document(path)
        case .array(let values): return values.values(database)
        case .map(let fields): return fields.values(database)
        case .serverTimestamp: return FieldValue.serverTimestamp()
        case .delete: return FieldValue.delete()
        case .incrementInteger(let by): return FieldValue.increment(by)
        case .incrementDouble(let by): return FieldValue.increment(by)
        case .arrayUnion(let values): return FieldValue.arrayUnion(values.values(database))
        case .arrayRemove(let values): return FieldValue.arrayRemove(values.values(database))
        }
    }
}

extension QuerySpec {
    func build(_ database: Firestore) throws -> Query {
        var query = isGroup ? database.collectionGroup(collection) : database.collection(collection)
        for filter in filters { query = try query.filtered(filter, database) }
        for order in orderBy { query = query.order(by: order.field, descending: order.descending) }
        if let limit {
            let count = Int(limit.count)
            query = limit.fromEnd ? query.limit(toLast: count) : query.limit(to: count)
        }
        if let start {
            let values = start.values.values(database)
            query = start.inclusive ? query.start(at: values) : query.start(after: values)
        }
        if let end {
            let values = end.values.values(database)
            query = end.inclusive ? query.end(at: values) : query.end(before: values)
        }
        return query
    }
}

private extension Query {
    func filtered(_ filter: FilterSpec, _ database: Firestore) throws -> Query {
        let (field, value) = (filter.field, filter.value.value(database))
        let list = { () throws -> [Any] in
            if let list = value as? [Any] { return list }
            throw NativeError(code: "invalid-argument", message: "The filter needs an array")
        }
        switch filter.comparison {
        case .equal: return whereField(field, isEqualTo: value)
        case .notEqual: return whereField(field, isNotEqualTo: value)
        case .lessThan: return whereField(field, isLessThan: value)
        case .lessThanOrEqual: return whereField(field, isLessThanOrEqualTo: value)
        case .greaterThan: return whereField(field, isGreaterThan: value)
        case .greaterThanOrEqual: return whereField(field, isGreaterThanOrEqualTo: value)
        case .arrayContains: return whereField(field, arrayContains: value)
        case .arrayContainsAny: return whereField(field, arrayContainsAny: try list())
        case .in: return whereField(field, in: try list())
        case .notIn: return whereField(field, notIn: try list())
        }
    }
}
