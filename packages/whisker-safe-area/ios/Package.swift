// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-safe-area",
    // The Swift macros of the Whisker package need macOS 13 at build time.
    platforms: [.iOS(.v13), .macOS(.v13)],
    products: [
        .library(name: "WhiskerSafeArea", targets: ["WhiskerSafeArea"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerSafeArea",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
