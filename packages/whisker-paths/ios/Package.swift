// swift-tools-version:5.9
//
// SwiftPM manifest for the `whisker-paths` module package's iOS half.
//
// No external SwiftPM dependency: the directory APIs live in
// `Foundation`, auto-linked on Apple platforms.

import PackageDescription

let package = Package(
    name: "whisker-paths",
    platforms: [.iOS(.v13)],
    products: [
        .library(name: "WhiskerPaths", targets: ["WhiskerPaths"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerPaths",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
