import AuthenticationServices
import Foundation
import WhiskerModule
#if canImport(UIKit)
import SafariServices
import UIKit
#else
import AppKit
#endif

final class WebBrowser: WebBrowserSpec {
    private let context: ModuleContext

    init(context: ModuleContext) { self.context = context }

    @MainActor func open(_ url: String) async throws {
        let url = try parse(url)
        #if canImport(UIKit)
        guard let presenter = context.viewController else { throw noWindow }
        let page = SafariPage(url)
        try await withTaskCancellationHandler {
            try await page.show(over: presenter)
        } onCancel: {
            Task { @MainActor in page.dismiss() }
        }
        #else
        guard NSWorkspace.shared.open(url) else {
            throw ModuleError.host(message: "no application opened the URL")
        }
        #endif
    }

    @MainActor func authenticate(
        _ url: String, _ redirectUrl: String, _ prefersEphemeral: Bool
    ) async throws -> String? {
        let url = try parse(url)
        guard let scheme = URL(string: redirectUrl)?.scheme else {
            throw ModuleError.host(message: "invalid redirect URL: \(redirectUrl)")
        }
        guard let window = context.window else { throw noWindow }
        let login = Login(window)
        return try await withTaskCancellationHandler {
            try await login.start(url, scheme, prefersEphemeral)
        } onCancel: {
            Task { @MainActor in login.cancel() }
        }
    }

    func close() {}
}

private let noWindow = ModuleError.host(message: "no window shows a Whisker view")

private func parse(_ url: String) throws -> URL {
    guard let parsed = URL(string: url) else {
        throw ModuleError.host(message: "invalid URL: \(url)")
    }
    return parsed
}

@MainActor private final class Login: NSObject, ASWebAuthenticationPresentationContextProviding {
    private let window: ASPresentationAnchor
    private var session: ASWebAuthenticationSession?
    private var waiting: CheckedContinuation<String?, Error>?

    init(_ window: ASPresentationAnchor) { self.window = window }

    func start(_ url: URL, _ scheme: String, _ ephemeral: Bool) async throws -> String? {
        try await withCheckedThrowingContinuation { continuation in
            waiting = continuation
            let session = ASWebAuthenticationSession(url: url, callbackURLScheme: scheme) {
                response, error in
                DispatchQueue.main.async {
                    if let response {
                        self.finish(.success(response.absoluteString))
                    } else if let error,
                        (error as? ASWebAuthenticationSessionError)?.code != .canceledLogin
                    {
                        self.finish(.failure(ModuleError.host(message: error.localizedDescription)))
                    } else {
                        self.finish(.success(nil))
                    }
                }
            }
            session.presentationContextProvider = self
            session.prefersEphemeralWebBrowserSession = ephemeral
            self.session = session
            if !session.start() {
                finish(.failure(ModuleError.host(message: "the login page could not be shown")))
            }
        }
    }

    func cancel() {
        session?.cancel()
        finish(.success(nil))
    }

    /// Runs up to twice, because the session may also report a cancel or a failed start.
    private func finish(_ result: Result<String?, Error>) {
        session = nil
        waiting?.resume(with: result)
        waiting = nil
    }

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        window
    }
}

#if canImport(UIKit)
@MainActor private final class SafariPage: NSObject, SFSafariViewControllerDelegate {
    private let safari: SFSafariViewController
    private var waiting: CheckedContinuation<Void, Never>?

    init(_ url: URL) {
        safari = SFSafariViewController(url: url)
        super.init()
        safari.delegate = self
    }

    func show(over presenter: UIViewController) async throws {
        presenter.present(safari, animated: true)
        guard safari.presentingViewController != nil else {
            throw ModuleError.host(message: "another screen is being shown or closed")
        }
        await withCheckedContinuation { waiting = $0 }
    }

    func dismiss() {
        afterTransition { [safari] in
            guard let presenter = safari.presentingViewController else { return self.finish() }
            presenter.dismiss(animated: true) { self.finish() }
        }
    }

    /// UIKit ignores a `dismiss` while the page is still sliding in.
    private func afterTransition(_ run: @escaping @MainActor () -> Void) {
        guard let transition = safari.transitionCoordinator else { return run() }
        transition.animate(alongsideTransition: nil) { _ in run() }
    }

    private func finish() {
        waiting?.resume()
        waiting = nil
    }

    nonisolated func safariViewControllerDidFinish(_ controller: SFSafariViewController) {
        MainActor.assumeIsolated { afterTransition { self.finish() } }
    }
}
#endif
