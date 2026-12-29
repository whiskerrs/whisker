import FirebaseCore
import Foundation
import WhiskerModule

final class DefaultApp: DefaultAppSpec {
    init(context: ModuleContext) {}

    func initialize() throws -> AppInfo {
        if FirebaseApp.app() == nil {
            guard let path = Bundle.main.path(forResource: "GoogleService-Info", ofType: "plist"),
                  let options = FirebaseOptions(contentsOfFile: path) else {
                throw NativeError(
                    code: "invalid-config",
                    message: "Missing or invalid GoogleService-Info.plist in the application bundle")
            }
            FirebaseApp.configure(options: options)
        }
        guard let app = FirebaseApp.app(), let projectID = app.options.projectID else {
            throw NativeError(
                code: "invalid-config", message: "Firebase application has no project ID")
        }
        return AppInfo(
            name: app.name, appId: app.options.googleAppID, projectId: projectID,
            storageBucket: app.options.storageBucket)
    }

    func close() {}
}
