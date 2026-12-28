import Foundation
import Kingfisher
import WhiskerModule

final class Prefetcher: PrefetcherSpec {
    init(context: ModuleContext) throws {
        super.init()
    }

    func prefetch(_ urls: [String], _ headers: [String: String]) {
        let urls = urls.compactMap(URL.init(string:)).filter { !$0.isFileURL }
        guard !urls.isEmpty else { return }
        #if canImport(UIKit)
        ImagePipeline.shared.prefetch(urls: urls, headers: headers)
        #else
        let resources = urls.map {
            KF.ImageResource(downloadURL: $0, cacheKey: cacheKey(for: $0, headers: headers))
        }
        let options = [.cacheOriginalImage] + requestOptions(headers: headers)
        ImagePrefetcher(resources: resources, options: options).start()
        #endif
    }

    func close() {}
}

/// URL plus the headers that shape the answer, since Kingfisher's caches are otherwise keyed by
/// URL alone.
func cacheKey(for url: URL, headers: [String: String]) -> String {
    guard !headers.isEmpty else { return url.absoluteString }
    let joined = headers
        .sorted { $0.key < $1.key }
        .map { "\($0.key)=\($0.value)" }
        .joined(separator: ";")
    return "\(url.absoluteString)|\(joined)"
}

func requestOptions(headers: [String: String]) -> KingfisherOptionsInfo {
    guard !headers.isEmpty else { return [] }
    return [.requestModifier(AnyModifier { request in
        var request = request
        for (name, value) in headers {
            request.setValue(value, forHTTPHeaderField: name)
        }
        return request
    })]
}
