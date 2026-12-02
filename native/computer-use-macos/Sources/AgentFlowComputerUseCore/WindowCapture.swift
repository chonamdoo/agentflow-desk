import CoreGraphics
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

public enum WindowCapture {
    public static func hasScreenRecordingPermission() -> Bool {
        CGPreflightScreenCaptureAccess()
    }

    public static func captureWindowPNGBase64(pid: pid_t, windowTitle: String?) async -> String? {
        guard hasScreenRecordingPermission() else {
            return nil
        }
        guard let content = try? await SCShareableContent.excludingDesktopWindows(
            false,
            onScreenWindowsOnly: true
        ) else {
            return nil
        }

        let candidates = content.windows.filter { window in
            window.owningApplication?.processID == pid
                && window.windowLayer == 0
                && window.frame.width > 1
                && window.frame.height > 1
        }
        guard !candidates.isEmpty else {
            return nil
        }

        let selectedWindow: SCWindow
        if let expectedTitle = windowTitle, !expectedTitle.isEmpty,
           let matched = candidates.first(where: { $0.title == expectedTitle }) {
            selectedWindow = matched
        } else {
            selectedWindow = candidates[0]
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
