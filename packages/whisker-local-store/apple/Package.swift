// swift-tools-version:5.9
//
// SwiftPM manifest for the `whisker-local-store` module package's Apple half.

import PackageDescription

let package = Package(
    name: "whisker-local-store",
    platforms: [.iOS(.v13), .macOS(.v14)],
    products: [
        .library(name: "WhiskerLocalStore", targets: ["WhiskerLocalStore"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerLocalStore",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
