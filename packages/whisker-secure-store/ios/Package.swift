// swift-tools-version:5.9
//
// SwiftPM manifest for the `whisker-secure-store` module package's iOS
// half.
//
// No external SwiftPM dependency: the Keychain APIs live in the system
// `Security` framework, which `import Security` auto-links on Apple
// platforms.

import PackageDescription

let package = Package(
    name: "whisker-secure-store",
    platforms: [.iOS(.v13)],
    products: [
        .library(name: "WhiskerSecureStore", targets: ["WhiskerSecureStore"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerSecureStore",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
