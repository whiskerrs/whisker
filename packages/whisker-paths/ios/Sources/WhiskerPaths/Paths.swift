import Foundation
import WhiskerModule

final class Paths: PathsSpec {
    init(context: ModuleContext) {}

    func directories() -> Directories {
        Directories(
            cache: search(.cachesDirectory),
            document: search(.documentDirectory),
            support: search(.applicationSupportDirectory),
            temp: NSTemporaryDirectory()
        )
    }

    /// The flag is stored on the inode, so a directory covers its current and future children.
    func setExcludedFromBackup(_ path: String, _ excluded: Bool) throws {
        var url = URL(fileURLWithPath: path)
        var values = URLResourceValues()
        values.isExcludedFromBackup = excluded
        try url.setResourceValues(values)
    }

    func close() {}

    /// The search only finds nothing in exotic sandbox configurations.
    private func search(_ directory: FileManager.SearchPathDirectory) -> String {
        NSSearchPathForDirectoriesInDomains(directory, .userDomainMask, true).first
            ?? NSTemporaryDirectory()
    }
}
