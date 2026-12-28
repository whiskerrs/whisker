// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-input",
    platforms: [.iOS(.v13), .macOS(.v14)],
    products: [
        .library(name: "WhiskerInput", targets: ["WhiskerInput"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerInput",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
