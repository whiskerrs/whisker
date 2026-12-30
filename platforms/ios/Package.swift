// swift-tools-version:5.9
//
// Local development mirror of the repository-root Whisker Swift package.

import PackageDescription

let package = Package(
    name: "Whisker",
    platforms: [.iOS(.v13), .macOS(.v14)],
    products: [
        .library(name: "WhiskerModule", targets: ["WhiskerModule"]),
        .library(name: "WhiskerRuntime", targets: ["WhiskerRuntime"]),
    ],
    targets: [
        .systemLibrary(name: "WhiskerCBridge", path: "Sources/WhiskerCBridge/include"),
        .target(
            name: "WhiskerModuleGuard",
            path: "Sources/WhiskerModuleGuard"
        ),
        .target(
            name: "WhiskerModule",
            dependencies: ["WhiskerCBridge", "WhiskerModuleGuard"],
            path: "Sources/WhiskerModule"
        ),
        .target(
            name: "WhiskerRuntime",
            dependencies: ["WhiskerModule"],
            path: "Sources/WhiskerRuntime"
        ),
        .target(
            name: "WhiskerHostConformanceStubs",
            path: "Tests/WhiskerHostConformanceStubs"
        ),
        .testTarget(
            name: "WhiskerHostConformanceTests",
            dependencies: [
                "WhiskerRuntime",
                "WhiskerModule",
                "WhiskerCBridge",
                "WhiskerHostConformanceStubs",
            ],
            path: "Tests/WhiskerHostConformance"
        ),
    ]
)
