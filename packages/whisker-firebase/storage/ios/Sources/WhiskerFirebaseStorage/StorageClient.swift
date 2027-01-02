import FirebaseStorage
import Foundation
import WhiskerModule

final class StorageClient: StorageClientSpec {
    init(context: ModuleContext) {}

    private var root: StorageReference { Storage.storage().reference() }

    func useEmulator(_ host: String, _ port: Int32) throws {
        Storage.storage().useEmulator(withHost: host, port: Int(port))
    }

    func putBytes(_ path: String, _ data: Data, _ attributes: Attributes) async throws -> ObjectInfo {
        try await attempt {
            info(try await root.child(path).putDataAsync(data, metadata: attributes.applied(to: .init())))
        }
    }

    func putFile(_ path: String, _ file: String, _ attributes: Attributes) async throws -> ObjectInfo {
        try await attempt {
            info(
                try await root.child(path).putFileAsync(
                    from: URL(fileURLWithPath: file), metadata: attributes.applied(to: .init())))
        }
    }

    func getBytes(_ path: String, _ maxSize: Int64) async throws -> Data {
        try await attempt { try await root.child(path).data(maxSize: maxSize) }
    }

    func writeToFile(_ path: String, _ file: String) async throws {
        try await attempt {
            _ = try await root.child(path).writeAsync(toFile: URL(fileURLWithPath: file))
        }
    }

    func downloadUrl(_ path: String) async throws -> String {
        try await attempt { try await root.child(path).downloadURL().absoluteString }
    }

    func getMetadata(_ path: String) async throws -> ObjectInfo {
        try await attempt { info(try await root.child(path).getMetadata()) }
    }

    /// A new `StorageMetadata` would send `metadata: null`, which clears the custom metadata.
    func updateMetadata(_ path: String, _ changes: Attributes) async throws -> ObjectInfo {
        try await attempt {
            let object = root.child(path)
            let current = try await object.getMetadata()
            return info(try await object.updateMetadata(changes.applied(to: current)))
        }
    }

    func delete(_ path: String) async throws {
        try await attempt { try await root.child(path).delete() }
    }

    func listAll(_ path: String) async throws -> Listing {
        try await attempt { listing(try await folder(path).listAll()) }
    }

    func list(_ path: String, _ maxResults: Int32, _ pageToken: String?) async throws -> Listing {
        try await attempt {
            let (folder, max) = (folder(path), Int64(maxResults))
            guard let pageToken else { return listing(try await folder.list(maxResults: max)) }
            return listing(try await folder.list(maxResults: max, pageToken: pageToken))
        }
    }

    func close() {}

    private func folder(_ path: String) -> StorageReference { path.isEmpty ? root : root.child(path) }
}

private func attempt<T>(_ body: () async throws -> T) async throws -> T {
    do {
        return try await body()
    } catch {
        let error = error as NSError
        let code = error.domain == StorageErrorDomain ? error.code : StorageErrorCode.unknown.rawValue
        throw NativeError(code: String(code), message: error.localizedDescription)
    }
}

private func listing(_ result: StorageListResult) -> Listing {
    Listing(
        items: result.items.map(\.fullPath), prefixes: result.prefixes.map(\.fullPath),
        nextPageToken: result.pageToken)
}

private func info(_ metadata: StorageMetadata) -> ObjectInfo {
    let millis = { (date: Date?) in date.map { Int64(($0.timeIntervalSince1970 * 1000).rounded()) } }
    return ObjectInfo(
        bucket: metadata.bucket, fullPath: metadata.path, name: metadata.name, size: metadata.size,
        generation: String(metadata.generation), md5Hash: metadata.md5Hash,
        createdMillis: millis(metadata.timeCreated), updatedMillis: millis(metadata.updated),
        attributes: Attributes(
            contentType: metadata.contentType, cacheControl: metadata.cacheControl,
            contentDisposition: metadata.contentDisposition, contentEncoding: metadata.contentEncoding,
            contentLanguage: metadata.contentLanguage, custom: metadata.customMetadata ?? [:]))
}

private extension Attributes {
    func applied(to metadata: StorageMetadata) -> StorageMetadata {
        if let contentType { metadata.contentType = contentType }
        if let cacheControl { metadata.cacheControl = cacheControl }
        if let contentDisposition { metadata.contentDisposition = contentDisposition }
        if let contentEncoding { metadata.contentEncoding = contentEncoding }
        if let contentLanguage { metadata.contentLanguage = contentLanguage }
        if !custom.isEmpty {
            metadata.customMetadata = (metadata.customMetadata ?? [:]).merging(custom) { $1 }
        }
        return metadata
    }
}
