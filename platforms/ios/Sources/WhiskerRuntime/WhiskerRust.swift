import WhiskerCBridge
import WhiskerModule

/// Connects the modules with the app's Rust library. Used by generated code.
public enum WhiskerRust {
    /// Runs on the main thread, before anything calls Rust.
    public static func connect() { _ = connected }

    private static let connected: Void = {
        #if !canImport(UIKit)
        MainActor.assumeIsolated { WhiskerWindows.connect() }
        #endif
        ModuleGlue.connect(
            { whisker_module_set_resolver($0) },
            finish: whisker_module_finish,
            notify: whisker_module_notify,
            ask: whisker_module_ask,
            askWithSurface: whisker_module_ask_with_surface)
        ModuleGlue.connect(
            ModuleGlue.ClassCalls(
                start: whisker_module_start_runtime,
                notify: whisker_module_notify_class,
                ask: whisker_module_ask_class,
                request: whisker_module_request,
                cancel: whisker_module_cancel_request))
    }()
}
