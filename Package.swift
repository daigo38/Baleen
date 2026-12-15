// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "Strata",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "Strata", targets: ["Strata"]),
        .executable(name: "strata-cli", targets: ["StrataCLI"]),
    ],
    targets: [
        .target(name: "Metrics"),
        .target(name: "StrataCore", dependencies: ["Metrics"]),
        .executableTarget(name: "Strata", dependencies: ["StrataCore"]),
        .executableTarget(name: "StrataCLI", dependencies: ["StrataCore"]),
        .testTarget(name: "StrataCoreTests", dependencies: ["StrataCore", "Metrics"]),
        .testTarget(name: "StrataAppTests", dependencies: ["Strata", "StrataCore"]),
    ]
)
