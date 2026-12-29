import GoogleUtilities_AppDelegateSwizzler
import WhiskerModule

/// Phone sign-in returns from its reCAPTCHA through the scene delegate. Auth proxies only scenes
/// that connect after it exists, and Whisker creates this object before they do.
final class AuthScenes: NSObject, AppEvents {
    override init() {
        super.init()
        GULSceneDelegateSwizzler.proxyOriginalSceneDelegate()
    }
}
