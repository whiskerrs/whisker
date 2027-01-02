import FirebaseAnalytics
import FirebaseCore
import Foundation
import WhiskerModule

final class AnalyticsClient: AnalyticsClientSpec {
    init(context: ModuleContext) {}

    func logEvent(_ name: String, _ params: [String: EventValue]) throws {
        try requireApp()
        Analytics.logEvent(name, parameters: params.mapValues(\.parameter))
    }

    func setUserId(_ id: String?) throws {
        try requireApp()
        Analytics.setUserID(id)
    }

    func setUserProperty(_ name: String, _ value: String?) throws {
        try requireApp()
        Analytics.setUserProperty(value, forName: name)
    }

    func setCollectionEnabled(_ enabled: Bool) throws {
        try requireApp()
        Analytics.setAnalyticsCollectionEnabled(enabled)
    }

    func setDefaultEventParameters(_ params: [String: EventValue]) throws {
        try requireApp()
        Analytics.setDefaultEventParameters(
            params.isEmpty ? nil : params.mapValues(\.parameter))
    }

    func resetAnalyticsData() throws {
        try requireApp()
        Analytics.resetAnalyticsData()
    }

    func appInstanceId() async throws -> String? {
        try requireApp()
        return Analytics.appInstanceID()
    }

    func setConsent(_ consent: Consent) throws {
        try requireApp()
        let changes: [ConsentType: Bool?] = [
            .analyticsStorage: consent.analyticsStorage, .adStorage: consent.adStorage,
            .adUserData: consent.adUserData, .adPersonalization: consent.adPersonalization,
        ]
        Analytics.setConsent(changes.compactMapValues { $0.map { $0 ? .granted : .denied } })
    }

    func setSessionTimeout(_ millis: Int64) throws {
        try requireApp()
        Analytics.setSessionTimeoutInterval(TimeInterval(millis) / 1000)
    }

    func close() {}

    /// The SDK raises an Objective-C exception without a configured app.
    private func requireApp() throws {
        guard FirebaseApp.app() != nil else {
            throw NativeError(
                code: "app-not-configured",
                message: "Call Analytics::instance() before using Analytics")
        }
    }
}

private extension EventValue {
    var parameter: Any {
        switch self {
        case .text(let value): return value
        case .integer(let value): return NSNumber(value: value)
        case .double(let value): return NSNumber(value: value)
        case .items(let items): return items.map { $0.mapValues(\.parameter) }
        }
    }
}

private extension ItemValue {
    var parameter: Any {
        switch self {
        case .text(let value): return value
        case .integer(let value): return NSNumber(value: value)
        case .double(let value): return NSNumber(value: value)
        }
    }
}
