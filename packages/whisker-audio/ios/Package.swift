// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-audio",
    platforms: [.iOS(.v13)],
    products: [
        .library(name: "WhiskerAudio", targets: ["WhiskerAudio"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerAudio",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
    ]
)
