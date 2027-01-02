// swift-tools-version:5.9

import PackageDescription

let package = Package(
    name: "whisker-svg",
    platforms: [.iOS(.v13), .macOS(.v14)],
    products: [
        .library(name: "WhiskerSvg", targets: ["WhiskerSvg"]),
    ],
    dependencies: [
        .package(url: "https://github.com/whiskerrs/whisker.git", exact: "0.1.26"),
    ],
    targets: [
        .target(
            name: "WhiskerSvg",
            dependencies: [
                .product(name: "WhiskerModule", package: "whisker"),
            ]
        ),
        .testTarget(
            name: "WhiskerSvgTests",
            dependencies: ["WhiskerSvg"]
        ),
    ]
)
