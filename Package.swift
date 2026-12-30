// swift-tools-version:5.9
//
// Remote-consumable iOS module API and Host runtime. Generated applications
// only compose WhiskerView; renderer implementation stays in this package.

import PackageDescription

let package = Package(
    name: "Whisker",
    platforms: [.iOS(.v13), .macOS(.v14)],
    products: [
        .library(name: "WhiskerModule", targets: ["WhiskerModule"]),
        .library(name: "WhiskerRuntime", targets: ["WhiskerRuntime"]),
    ],
    targets: [
        .systemLibrary(
            name: "WhiskerCBridge",
            path: "platforms/ios/Sources/WhiskerCBridge/include"
        ),
        .target(
            name: "WhiskerModuleGuard",
            path: "platforms/ios/Sources/WhiskerModuleGuard"
        ),
        .target(
            name: "WhiskerModule",
            dependencies: ["WhiskerCBridge", "WhiskerModuleGuard"],
            path: "platforms/ios/Sources/WhiskerModule"
        ),
        .target(
            name: "WhiskerRuntime",
            dependencies: ["WhiskerModule"],
            path: "platforms/ios/Sources/WhiskerRuntime"
        ),
    ]
)
