import Foundation
import SwiftUI

public struct QrScannerGate: Sendable, Equatable {
    public private(set) var isArmed: Bool = true
    public let rearmDelay: TimeInterval
    public let duplicateSuppressionInterval: TimeInterval
    private var lastRejectedCode: String?
    private var lastRejectedAt: Date?

    public init(rearmDelay: TimeInterval = 0.5, duplicateSuppressionInterval: TimeInterval = 1.5) {
        self.rearmDelay = rearmDelay
        self.duplicateSuppressionInterval = duplicateSuppressionInterval
    }

    public mutating func shouldDeliver(_ code: String, at now: Date = Date()) -> Bool {
        guard isArmed else { return false }
        if lastRejectedCode == code,
           let lastRejectedAt,
           now.timeIntervalSince(lastRejectedAt) < duplicateSuppressionInterval {
            return false
        }
        isArmed = false
        return true
    }

    public mutating func markRejected(_ code: String, at now: Date = Date()) {
        lastRejectedCode = code
        lastRejectedAt = now
    }

    public mutating func rearm() {
        isArmed = true
    }
}

#if os(iOS)
@preconcurrency import AVFoundation
import UIKit

/// Camera QR reader. Reports the first QR payload it sees; re-arms after a short debounce if rejected.
struct QrScannerView: UIViewRepresentable {
    let onCode: (String) -> Bool

    static var isAvailable: Bool {
        AVCaptureDevice.default(for: .video) != nil
    }

    func makeCoordinator() -> Coordinator { Coordinator(onCode: onCode) }

    func makeUIView(context: Context) -> PreviewView {
        let view = PreviewView()
        let session = AVCaptureSession()
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device),
              session.canAddInput(input) else { return view }
        session.addInput(input)
        let output = AVCaptureMetadataOutput()
        if session.canAddOutput(output) {
            session.addOutput(output)
            output.setMetadataObjectsDelegate(context.coordinator, queue: .main)
            output.metadataObjectTypes = [.qr]
        }
        view.previewLayer.session = session
        view.previewLayer.videoGravity = .resizeAspectFill
        context.coordinator.session = session
        DispatchQueue.global(qos: .userInitiated).async { session.startRunning() }
        return view
    }

    func updateUIView(_ uiView: PreviewView, context: Context) {
        context.coordinator.onCode = onCode
    }

    static func dismantleUIView(_ uiView: PreviewView, coordinator: Coordinator) {
        coordinator.cancelPendingRearm()
        coordinator.session?.stopRunning()
    }

    final class PreviewView: UIView {
        override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
        var previewLayer: AVCaptureVideoPreviewLayer { layer as! AVCaptureVideoPreviewLayer }
    }

    @MainActor
    final class Coordinator: NSObject, AVCaptureMetadataOutputObjectsDelegate {
        var onCode: (String) -> Bool
        var session: AVCaptureSession?
        private var gate = QrScannerGate()
        private var rearmTask: Task<Void, Never>?

        init(onCode: @escaping (String) -> Bool) { self.onCode = onCode }

        func cancelPendingRearm() {
            rearmTask?.cancel()
            rearmTask = nil
        }

        nonisolated func metadataOutput(
            _ output: AVCaptureMetadataOutput,
            didOutput objects: [AVMetadataObject],
            from connection: AVCaptureConnection
        ) {
            guard let code = (objects.first as? AVMetadataMachineReadableCodeObject)?.stringValue else { return }
            MainActor.assumeIsolated {
                guard gate.shouldDeliver(code) else { return }
                if !onCode(code) {
                    gate.markRejected(code)
                    let delay = gate.rearmDelay
                    rearmTask?.cancel()
                    rearmTask = Task { @MainActor [weak self] in
                        try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
                        guard !Task.isCancelled else { return }
                        self?.gate.rearm()
                    }
                }
            }
        }
    }
}
#else
struct QrScannerView: View {
    let onCode: (String) -> Bool
    static var isAvailable: Bool { false }
    var body: some View { EmptyView() }
}
#endif
