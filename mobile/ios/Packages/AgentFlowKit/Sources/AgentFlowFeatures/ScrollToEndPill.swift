import AgentFlowDesignSystem
import SwiftUI

@MainActor
@Observable
final class ScrollToEndTracker {
    static let revealDistance: CGFloat = 160
    static let hideDistance: CGFloat = 48
    static let minimumViewportHeight: CGFloat = 160

    private(set) var isShown = false
    private(set) var hasNewResponse = false
    @ObservationIgnored var jump: (@MainActor () -> Void)?
    @ObservationIgnored private var isEnabled = true
    @ObservationIgnored private var isAwayFromEnd = false
    @ObservationIgnored private var lastDistanceFromEnd: CGFloat = 0
    @ObservationIgnored private var viewportHeight: CGFloat = 0
    @ObservationIgnored private var pillFrame = CGRect.null
    @ObservationIgnored private var decisionFrames: [String: CGRect] = [:]

    func scrolled(distanceFromEnd: CGFloat, viewportHeight: CGFloat) {
        self.lastDistanceFromEnd = distanceFromEnd
        self.viewportHeight = viewportHeight
        if distanceFromEnd >= Self.revealDistance {
            isAwayFromEnd = true
        } else if distanceFromEnd <= Self.hideDistance {
            isAwayFromEnd = false
            if hasNewResponse { hasNewResponse = false }
        }
        refresh()
    }

    func markNewResponse() {
        guard lastDistanceFromEnd > Self.hideDistance else { return }
        if !hasNewResponse { hasNewResponse = true }
        refresh()
    }

    func clearNewResponse() {
        guard hasNewResponse else { return }
        hasNewResponse = false
        refresh()
    }

    func pillMoved(to frame: CGRect) {
        pillFrame = frame
        refresh()
    }

    func decisionMoved(_ id: String, to frame: CGRect?) {
        decisionFrames[id] = frame
        refresh()
    }

    func setEnabled(_ enabled: Bool) {
        isEnabled = enabled
        if !enabled {
            reset()
        } else {
            refresh()
        }
    }

    func reset() {
        isAwayFromEnd = false
        lastDistanceFromEnd = 0
        hasNewResponse = false
        viewportHeight = 0
        refresh()
    }

    private func refresh() {
        let far = isAwayFromEnd || (hasNewResponse && lastDistanceFromEnd > Self.hideDistance)
        let next = isEnabled
            && far
            && viewportHeight >= Self.minimumViewportHeight
            && !decisionFrames.values.contains { $0.intersects(pillFrame) }
        if next != isShown { isShown = next }
    }
}

struct ScrollToEndPill: View {
    static let accessibilityId = "scroll-to-end"
    static let height: CGFloat = 36

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let tracker: ScrollToEndTracker

    var body: some View {
        face
            .hidden()
            .fixedSize()
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { tracker.pillMoved(to: $0) }
            .overlay {
                if tracker.isShown {
                    Button {
                        tracker.clearNewResponse()
                        tracker.jump?()
                    } label: {
                        face
                    }
                    .buttonStyle(TactilePillButtonStyle())
                    .fixedSize()
                    .accessibilityLabel(tracker.hasNewResponse ? "새 응답 · \(NaraCopy.scrollToEnd)" : NaraCopy.scrollToEnd)
                    .accessibilityIdentifier(Self.accessibilityId)
                    .transition(.opacity)
                }
            }
            .allowsHitTesting(tracker.isShown)
            .accessibilityHidden(!tracker.isShown)
            .animation(reduceMotion ? nil : .easeOut(duration: AgentFlowDuration.d2), value: tracker.isShown)
    }

    private var face: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let lift = AgentFlowElevation.lift2
        let icon = Image(systemName: "chevron.down")
            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
            .foregroundStyle(palette.fg)
        let shape = Capsule()
        return HStack(spacing: AgentFlowSpace.u1) {
            icon
            if tracker.hasNewResponse {
                Text("새 응답")
                    .font(AgentFlowFont.xxs)
                    .fontWeight(.medium)
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, tracker.hasNewResponse ? AgentFlowSpace.u3 : 0)
        .frame(minWidth: Self.height, minHeight: Self.height)
        .background(
            shape.fill(
                palette.lift.shadow(
                    .drop(
                        color: lift.shadowColor(isDark: isDark),
                        radius: lift.shadowRadius(isDark: isDark),
                        x: 0,
                        y: lift.shadowY()
                    )
                )
            )
        )
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .frame(minWidth: AgentFlowLayout.controlMinHeight, minHeight: AgentFlowLayout.controlMinHeight)
        .contentShape(shape)
    }
}

private struct DecisionFrameReporter: ViewModifier {
    @Environment(ScrollToEndTracker.self) private var tracker: ScrollToEndTracker?
    let id: String
    let isPending: Bool

    func body(content: Content) -> some View {
        content
            .onGeometryChange(for: CGRect?.self) { [isPending] proxy in
                isPending ? proxy.frame(in: .global) : nil
            } action: { frame in
                tracker?.decisionMoved(id, to: frame)
            }
            .onDisappear { tracker?.decisionMoved(id, to: nil) }
    }
}

private struct ScrollToEndTrackerOverrideKey: EnvironmentKey {
    static let defaultValue: ScrollToEndTracker? = nil
}

extension EnvironmentValues {
    var scrollToEndTrackerOverride: ScrollToEndTracker? {
        get { self[ScrollToEndTrackerOverrideKey.self] }
        set { self[ScrollToEndTrackerOverrideKey.self] = newValue }
    }
}

extension View {
    func scrollToEndPill(
        _ tracker: ScrollToEndTracker,
        isEnabled: Bool = true,
        gap: CGFloat = AgentFlowSpace.u2
    ) -> some View {
        let touchOverhang = (AgentFlowLayout.controlMinHeight - ScrollToEndPill.height) / 2
        return overlay(alignment: .bottom) {
            ScrollToEndPill(tracker: tracker)
                .padding(.bottom, gap)
                .offset(y: touchOverhang)
        }
        .onChange(of: isEnabled, initial: true) { _, enabled in
            tracker.setEnabled(enabled)
        }
        .environment(tracker)
    }

    func hidesScrollToEndPill(id: String, while isPending: Bool) -> some View {
        modifier(DecisionFrameReporter(id: id, isPending: isPending))
    }
}
