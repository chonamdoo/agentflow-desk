// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "AgentFlowKit",
    platforms: [
        .iOS(.v17),
        .macOS(.v14)
    ],
    products: [
        .library(name: "AgentFlowDomain", targets: ["AgentFlowDomain"]),
        .library(name: "AgentFlowAGUI", targets: ["AgentFlowAGUI"]),
        .library(name: "AgentFlowData", targets: ["AgentFlowData"]),
        .library(name: "AgentFlowDesignSystem", targets: ["AgentFlowDesignSystem"]),
        .library(name: "AgentFlowFeatures", targets: ["AgentFlowFeatures"])
    ],
    dependencies: [
        .package(url: "https://github.com/hmlongco/Factory.git", from: "2.4.12"),
        .package(url: "https://github.com/kean/Nuke.git", from: "12.8.0")
    ],
    targets: [
        .target(
            name: "AgentFlowDomain",
            dependencies: []
        ),
        .target(
            name: "AgentFlowAGUI",
            dependencies: ["AgentFlowDomain"]
        ),
        .target(
            name: "AgentFlowData",
            dependencies: [
                "AgentFlowDomain",
                "AgentFlowAGUI",
                .product(name: "Factory", package: "Factory")
            ]
        ),
        .target(
            name: "AgentFlowDesignSystem",
            dependencies: [
                "AgentFlowDomain",
                .product(name: "Nuke", package: "Nuke"),
                .product(name: "NukeUI", package: "Nuke")
            ],
            resources: [
                .process("Resources")
            ]
        ),
        .target(
            name: "AgentFlowFeatures",
            dependencies: [
                "AgentFlowDomain",
                "AgentFlowAGUI",
                "AgentFlowData",
                "AgentFlowDesignSystem",
                .product(name: "Factory", package: "Factory")
            ]
        ),
        .testTarget(
            name: "AgentFlowKitTests",
            dependencies: [
                "AgentFlowDomain",
                "AgentFlowAGUI",
                "AgentFlowData",
                "AgentFlowDesignSystem",
                "AgentFlowFeatures"
            ]
        )
    ]
)
