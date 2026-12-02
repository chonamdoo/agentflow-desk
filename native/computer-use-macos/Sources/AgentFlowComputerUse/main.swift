import AgentFlowComputerUseCore
import Darwin
import Foundation

private enum CLIMode {
    case version
    case status
    case permissions(PermissionPane)
    case agent(socketPath: String, tokenFile: String, allowUnsignedPeer: Bool)
}

private func parseArguments(_ arguments: [String]) throws -> CLIMode {
    let args = Array(arguments.dropFirst())
    guard let first = args.first else {
        throw HelperError(
            code: .invalidParams,
            message: "expected --agent, --status, --permissions, or --version"
        )
    }

    switch first {
    case "--version":
        return .version
    case "--status":
        return .status
    case "--permissions":
        var pane: PermissionPane = .accessibility
        var index = 1
        while index < args.count {
            if args[index] == "--pane" {
                guard index + 1 < args.count,
                      let parsed = PermissionPane(rawValue: args[index + 1]) else {
                    throw HelperError(
                        code: .invalidParams,
                        message: "expected --pane accessibility|screen_recording"
                    )
                }
                pane = parsed
                index += 2
            } else {
                throw HelperError(code: .invalidParams, message: "unknown argument '\(args[index])'")
            }
        }
        return .permissions(pane)
    case "--agent":
        var socketPath: String?
        var tokenFile: String?
        var allowUnsignedPeer = false
        var index = 0
        while index < args.count {
            switch args[index] {
            case "--agent":
                guard index + 1 < args.count else {
                    throw HelperError(code: .invalidParams, message: "--agent requires a socket path")
                }
                socketPath = args[index + 1]
                index += 2
            case "--token-file":
                guard index + 1 < args.count else {
                    throw HelperError(code: .invalidParams, message: "--token-file requires a path")
                }
                tokenFile = args[index + 1]
                index += 2
            case "--allow-unsigned-peer":
                allowUnsignedPeer = true
                index += 1
            default:
                throw HelperError(code: .invalidParams, message: "unknown argument '\(args[index])'")
            }
        }
        guard let resolvedSocketPath = socketPath, !resolvedSocketPath.isEmpty else {
            throw HelperError(code: .invalidParams, message: "--agent socket path is required")
        }
        guard let resolvedTokenFile = tokenFile, !resolvedTokenFile.isEmpty else {
            throw HelperError(code: .invalidParams, message: "--token-file is required")
        }
        return .agent(
            socketPath: resolvedSocketPath,
            tokenFile: resolvedTokenFile,
            allowUnsignedPeer: allowUnsignedPeer
        )
    default:
        throw HelperError(code: .invalidParams, message: "unknown flag '\(first)'")
    }
}

private func writeStderr(_ message: String) {
    if let data = "\(message)\n".data(using: .utf8) {
        FileHandle.standardError.write(data)
    }
}

private final class ServerHolder: @unchecked Sendable {
    private let lock = NSLock()
    private var server: UnixSocketServer?

    func attach(_ server: UnixSocketServer) {
        lock.lock()
        self.server = server
        lock.unlock()
    }

    func shutdownAndExit() -> Never {
        lock.lock()
        let activeServer = server
        server = nil
        lock.unlock()
        activeServer?.stop()
        Darwin.exit(0)
    }
}

private var retainedLifecycleSources: [AnyObject] = []

private func runAgent(socketPath: String, tokenFile: String, allowUnsignedPeer: Bool) throws {
    if getppid() <= 1 {
        Darwin.exit(0)
    }

    signal(SIGPIPE, SIG_IGN)
    signal(SIGTERM, SIG_IGN)
    signal(SIGINT, SIG_IGN)

    let token = try PeerAuth.loadToken(fromPath: tokenFile)
    let holder = ServerHolder()
    let server = UnixSocketServer(
        socketPath: socketPath,
        expectedToken: token,
        allowUnsignedPeer: allowUnsignedPeer,
        onAuthenticatedClientDisconnect: {
            holder.shutdownAndExit()
        }
    )
    holder.attach(server)
    try server.start()

    let signalQueue = DispatchQueue(label: "com.agentflow.desk.computer-use.signals")
    let termSource = DispatchSource.makeSignalSource(signal: SIGTERM, queue: signalQueue)
    termSource.setEventHandler {
        holder.shutdownAndExit()
    }
    termSource.resume()

    let intSource = DispatchSource.makeSignalSource(signal: SIGINT, queue: signalQueue)
    intSource.setEventHandler {
        holder.shutdownAndExit()
    }
    intSource.resume()

    var lifecycleHandles: [AnyObject] = [termSource, intSource]
    if let parentWatchdog = ParentWatchdog.start(
        onParentExit: {
            holder.shutdownAndExit()
        }
    ) {
        lifecycleHandles.append(parentWatchdog)
    }
    retainedLifecycleSources = lifecycleHandles

    dispatchMain()
}

do {
    let mode = try parseArguments(CommandLine.arguments)
    let driver = AccessibilityDriver()

    switch mode {
    case .version:
        print(HelperConstants.version)
    case .status:
        let json = try WireCodec.encodeString(driver.permissionsStatus())
        print(json)
    case .permissions(let pane):
        let opened = driver.openPermissions(pane: pane)
        guard opened else {
            writeStderr("failed to open System Settings pane '\(pane.rawValue)'")
            Darwin.exit(1)
        }
        let json = try WireCodec.encodeString(OpenPermissionsResult(opened: true))
        print(json)
    case .agent(let socketPath, let tokenFile, let allowUnsignedPeer):
        try runAgent(
            socketPath: socketPath,
            tokenFile: tokenFile,
            allowUnsignedPeer: allowUnsignedPeer
        )
    }
} catch let error as HelperError {
    writeStderr("\(error.code.rawValue): \(error.message)")
    Darwin.exit(2)
} catch {
    writeStderr(error.localizedDescription)
    Darwin.exit(2)
}
