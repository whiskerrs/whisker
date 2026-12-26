// swift-tools-version:5.9
//
// SwiftPM manifest for the `whisker-haptics` module's iOS
// half.
//
// No external SwiftPM dependency: `UIImpactFeedbackGenerator` /
// `UISelectionFeedbackGenerator` / `UINotificationFeedbackGenerator`
// live in the system `UIKit` framework (auto-linked).

import PackageDescription

let package = Package(
    name: "whisker-haptics",
    // The Swift macros of the Whisker package need macOS 13 at build time.
    platforms: [.iOS(.v13), .macOS(.v13)],
    products: [
        .library(name: "WhiskerHaptics", targets: ["WhiskerHaptics"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerHaptics",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
