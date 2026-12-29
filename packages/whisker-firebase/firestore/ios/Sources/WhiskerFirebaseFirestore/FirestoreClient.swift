import FirebaseFirestore
import WhiskerModule

final class FirestoreClient: FirestoreClientSpec {
    init(context: ModuleContext) {}

    func useEmulator(_ host: String, _ port: Int32) throws {
        try Database.useEmulator("\(host):\(port)")
    }

    func newDocumentId(_ collection: String) throws -> String {
        Database.use().collection(collection).document().documentID
    }

    func getDocument(_ path: String, _ source: ReadFrom) async throws -> DocumentData {
        let database = Database.use()
        let document = try await attempt {
            try await database.document(path).getDocument(source: source.source)
        }
        return try converted { try document.data(database) }
    }

    func getQuery(_ query: QuerySpec, _ source: ReadFrom) async throws -> QueryData {
        let database = Database.use()
        let query = try query.build(database)
        let results = try await attempt { try await query.getDocuments(source: source.source) }
        return try converted { try results.data(database) }
    }

    func count(_ query: QuerySpec) async throws -> Int64 {
        let query = try query.build(Database.use())
        return try await attempt {
            try await query.count.getAggregation(source: .server).count.int64Value
        }
    }

    func commit(_ writes: [WriteOp]) async throws {
        let database = Database.use()
        let batch = database.batch()
        for write in writes { batch.add(write, database) }
        try await attempt { try await batch.commit() }
    }

    func close() {}
}

final class DocumentListener: DocumentListenerSpec {
    private var registration: ListenerRegistration?

    init(context: ModuleContext, path: String, includeMetadataChanges: Bool) {
        super.init()
        let database = Database.use()
        registration = database.document(path)
            .addSnapshotListener(includeMetadataChanges: includeMetadataChanges) { [weak self] in
                self?.deliver($0, $1, database)
            }
    }

    private func deliver(_ snapshot: DocumentSnapshot?, _ error: Error?, _ database: Firestore) {
        guard let snapshot else { return onError(nativeError(error)) }
        do { onChange(try converted { try snapshot.data(database) }) } catch { onError(nativeError(error)) }
    }

    func close() { registration?.remove() }
}

final class QueryListener: QueryListenerSpec {
    private var registration: ListenerRegistration?

    init(context: ModuleContext, query: QuerySpec, includeMetadataChanges: Bool) throws {
        let database = Database.use()
        let query = try query.build(database)
        super.init()
        registration = query
            .addSnapshotListener(includeMetadataChanges: includeMetadataChanges) { [weak self] in
                self?.deliver($0, $1, database)
            }
    }

    private func deliver(_ snapshot: QuerySnapshot?, _ error: Error?, _ database: Firestore) {
        guard let snapshot else { return onError(nativeError(error)) }
        do { onChange(try converted { try snapshot.data(database) }) } catch { onError(nativeError(error)) }
    }

    func close() { registration?.remove() }
}

/// The SDK stops the app when its settings change after the first operation, so this outlives
/// the objects of one runtime.
private enum Database {
    private static var isUsed = false
    private static var emulator: String?

    static func use() -> Firestore {
        isUsed = true
        return Firestore.firestore()
    }

    static func useEmulator(_ endpoint: String) throws {
        if emulator == endpoint { return }
        guard !isUsed && emulator == nil else {
            throw NativeError(
                code: "failed-precondition",
                message: "Configure the emulator once, before the first Firestore operation")
        }
        let database = Firestore.firestore()
        let settings = database.settings
        settings.host = endpoint
        // The emulator has no TLS, and `useEmulator` of the SDK sets only the host.
        settings.isSSLEnabled = false
        database.settings = settings
        emulator = endpoint
    }
}

private extension ReadFrom {
    var source: FirestoreSource {
        switch self {
        case .serverOrCache: return .default
        case .server: return .server
        case .cache: return .cache
        }
    }
}

private extension WriteBatch {
    func add(_ write: WriteOp, _ database: Firestore) {
        switch write {
        case .set(let path, let data, let merge):
            let (document, data) = (database.document(path), data.values(database))
            switch merge {
            case .overwrite: setData(data, forDocument: document)
            case .all: setData(data, forDocument: document, merge: true)
            case .fields(let fields): setData(data, forDocument: document, mergeFields: fields)
            }
        case .update(let path, let data):
            updateData(data.values(database), forDocument: database.document(path))
        case .delete(let path): deleteDocument(database.document(path))
        }
    }
}
