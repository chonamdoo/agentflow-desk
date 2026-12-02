import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

public struct WindowCaptureCandidate: Sendable, Equatable {
    public let windowId: CGWindowID
    public let ownerPid: pid_t
    public let windowLayer: Int
    public let frame: CGRect
    public let title: String

    public init(
        windowId: CGWindowID,
        ownerPid: pid_t,
        windowLayer: Int = 0,
        frame: CGRect,
        title: String = ""
    ) {
        self.windowId = windowId
        self.ownerPid = ownerPid
        self.windowLayer = windowLayer
        self.frame = frame
        self.title = title
    }
}

public enum WindowCapture {
    public static func hasScreenRecordingPermission() -> Bool {
        CGPreflightScreenCaptureAccess()
    }

    public static func selectWindowCandidate(
        from candidates: [WindowCaptureCandidate],
        pid: pid_t,
        windowId: CGWindowID? = nil,
        windowTitle: String? = nil
    ) -> WindowCaptureCandidate? {
        let eligible = candidates.filter { window in
            window.ownerPid == pid
                && window.windowLayer == 0
                && window.frame.width > 1
                && window.frame.height > 1
        }
        guard !eligible.isEmpty else {
            return nil
        }
        if let windowId {
            return eligible.first(where: { $0.windowId == windowId })
        }
        if let expectedTitle = windowTitle, !expectedTitle.isEmpty {
            let titleMatches = eligible.filter { $0.title == expectedTitle }
            return titleMatches.count == 1 ? titleMatches[0] : nil
        }
        return eligible.count == 1 ? eligible[0] : nil
    }

    public static func captureWindowPNGBase64(
        pid: pid_t,
        windowId: CGWindowID? = nil,
        windowTitle: String?
    ) async -> String? {
        guard hasScreenRecordingPermission() else {
            return nil
        }
        guard let content = try? await SCShareableContent.excludingDesktopWindows(
            false,
            onScreenWindowsOnly: true
        ) else {
            return nil
        }

        let candidates = content.windows.compactMap { window -> WindowCaptureCandidate? in
            guard let ownerPid = window.owningApplication?.processID else {
                return nil
            }
            return WindowCaptureCandidate(
                windowId: window.windowID,
                ownerPid: ownerPid,
                windowLayer: window.windowLayer,
                frame: window.frame,
                title: window.title ?? ""
            )
        }
        guard let selectedCandidate = selectWindowCandidate(
            from: candidates,
            pid: pid,
            windowId: windowId,
            windowTitle: windowTitle
        ),
        let selectedWindow = content.windows.first(where: {
            $0.windowID == selectedCandidate.windowId
        }) else {
            return nil
        }

        let filter = SCContentFilter(desktopIndependentWindow: selectedWindow)
        let configuration = SCStreamConfiguration()
        configuration.width = max(1, Int(selectedWindow.frame.width.rounded()))
        configuration.height = max(1, Int(selectedWindow.frame.height.rounded()))
        configuration.showsCursor = false
        configuration.ignoreShadowsSingleWindow = true

        guard let image = try? await SCScreenshotManager.captureImage(
            contentFilter: filter,
            configuration: configuration
        ) else {
            return nil
        }

        guard let pngData = encodePNG(image) else {
            return nil
        }
        return pngData.base64EncodedString()
    }

    private static func encodePNG(_ image: CGImage) -> Data? {
        let buffer = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            buffer as CFMutableData,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            return nil
        }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else {
            return nil
        }
        return buffer as Data
    }
}
