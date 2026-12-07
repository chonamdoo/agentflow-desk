// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "AgentFlowKitRealServerTests",
    platforms: [
        .macOS(.v14)
    ],
    dependencies: [
        .package(path: "../AgentFlowKit")
    ],
    targets: [
        .testTarget(
            name: "AgentFlowKitRealServerTests",
            dependencies: [
                .product(name: "AgentFlowDomain", package: "AgentFlowKit"),
                .product(name: "AgentFlowAGUI", package: "AgentFlowKit"),
                .product(name: "AgentFlowData", package: "AgentFlowKit"),
                .product(name: "AgentFlowFeatures", package: "AgentFlowKit")
            ]
        )
    ]
)
