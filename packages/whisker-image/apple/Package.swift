// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-image",
    platforms: [.iOS(.v13), .macOS(.v14)],
    products: [
        .library(name: "WhiskerImage", targets: ["WhiskerImage"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
        .package(url: "https://github.com/onevcat/Kingfisher.git", from: "7.12.0"),
    ],
    targets: [
        .target(
            name: "WhiskerImage",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
                .product(name: "Kingfisher", package: "Kingfisher"),
            ]
        ),
    ]
)
