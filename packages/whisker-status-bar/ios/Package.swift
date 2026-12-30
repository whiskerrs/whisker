// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-status-bar",
    platforms: [.iOS(.v13)],
    products: [
        .library(name: "WhiskerStatusBar", targets: ["WhiskerStatusBar"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerStatusBar",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
