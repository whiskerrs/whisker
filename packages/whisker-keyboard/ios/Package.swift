// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-keyboard",
    // The Swift macros of the Whisker package need macOS 13 at build time.
    platforms: [.iOS(.v13), .macOS(.v13)],
    products: [
        .library(name: "WhiskerKeyboard", targets: ["WhiskerKeyboard"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerKeyboard",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
