// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "AgentFlowComputerUse",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .library(
            name: "AgentFlowComputerUseCore",
            targets: ["AgentFlowComputerUseCore"]
        ),
        .executable(
            name: "AgentFlowComputerUse",
            targets: ["AgentFlowComputerUse"]
        )
    ],
    targets: [
        .target(
            name: "AgentFlowComputerUseCore",
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("ApplicationServices"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("ScreenCaptureKit"),
                .linkedFramework("Security")
            ]
        ),
        .executableTarget(
            name: "AgentFlowComputerUse",
            dependencies: ["AgentFlowComputerUseCore"]
        ),
        .testTarget(
            name: "AgentFlowComputerUseCoreTests",
            dependencies: ["AgentFlowComputerUseCore"]
        )
    ]
)
