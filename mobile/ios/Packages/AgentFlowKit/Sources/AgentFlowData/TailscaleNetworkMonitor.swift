import AgentFlowDomain
import Darwin
import Foundation
import Network

public final class TailscaleNetworkMonitor: Sendable {
    public init() {}

    public func currentStatus() async -> VpnInterfaceStatus {
        let interfaces = Self.inspectInterfaces()
        let pathConnected = await Self.probeNetworkPathSatisfied()
        let hasUtun = interfaces.names.contains { $0.hasPrefix("utun") || $0.hasPrefix("ipsec") }
        return VpnInterfaceStatus(
            isConnected: pathConnected && (hasUtun || interfaces.tailscaleIPv4 != nil),
            hasUtunInterface: hasUtun,
            tailscaleIPv4: interfaces.tailscaleIPv4,
            interfaceNames: interfaces.names
        )
    }

    private static func probeNetworkPathSatisfied() async -> Bool {
        await withCheckedContinuation { continuation in
            let monitor = NWPathMonitor()
            let queue = DispatchQueue(label: "app.agentflow.vpn.probe")
            let resumed = LockedFlag()
            monitor.pathUpdateHandler = { path in
                if resumed.markIfUnset() {
                    monitor.cancel()
                    continuation.resume(returning: path.status == .satisfied)
                }
            }
            monitor.start(queue: queue)
            queue.asyncAfter(deadline: .now() + 0.5) {
                if resumed.markIfUnset() {
                    monitor.cancel()
                    continuation.resume(returning: false)
                }
            }
        }
    }

    private static func inspectInterfaces() -> (names: [String], tailscaleIPv4: String?) {
        var ifaddrPointer: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&ifaddrPointer) == 0, let firstAddr = ifaddrPointer else {
            return ([], nil)
        }
        defer { freeifaddrs(ifaddrPointer) }

        var names: Set<String> = []
        var tailscaleIP: String?
        var cursor: UnsafeMutablePointer<ifaddrs>? = firstAddr

        while let current = cursor {
            let flags = Int32(current.pointee.ifa_flags)
            let isUp = (flags & IFF_UP) != 0 && (flags & IFF_RUNNING) != 0
            if isUp, let namePtr = current.pointee.ifa_name {
                let name = String(cString: namePtr)
                if name.hasPrefix("utun") || name.hasPrefix("en") || name.hasPrefix("pdp_ip") {
                    names.insert(name)
                }
                if let addr = current.pointee.ifa_addr, addr.pointee.sa_family == UInt8(AF_INET) {
                    var hostname = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                    let result = getnameinfo(
                        addr,
                        socklen_t(addr.pointee.sa_len),
                        &hostname,
                        socklen_t(hostname.count),
                        nil,
                        0,
                        NI_NUMERICHOST
                    )
                    if result == 0 {
                        let ip = hostname.withUnsafeBufferPointer { buffer -> String in
                            guard let base = buffer.baseAddress else { return "" }
                            return String(cString: base)
                        }
                        if TailscaleAddressClassifier.isTailscaleCGNATIPv4(ip) {
                            tailscaleIP = ip
                        }
                    }
                }
            }
            cursor = current.pointee.ifa_next
        }

        return (names.sorted(), tailscaleIP)
    }
}

private final class LockedFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var flag = false

    func markIfUnset() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if flag { return false }
        flag = true
        return true
    }
}
