import AgentFlowDesignSystem
import SwiftUI

@MainActor
@Observable
final class ScrollToEndTracker {
    static let revealDistance: CGFloat = 160
    static let hideDistance: CGFloat = 48
    static let minimumViewportHeight: CGFloat = 160

    private(set) var isShown = false
    @ObservationIgnored var jump: (@MainActor () -> Void)?
    @ObservationIgnored private var isEnabled = true
    @ObservationIgnored private var isAwayFromEnd = false
    @ObservationIgnored private var viewportHeight: CGFloat = 0
    @ObservationIgnored private var pillFrame = CGRect.null
    @ObservationIgnored private var decisionFrames: [String: CGRect] = [:]

    func scrolled(distanceFromEnd: CGFloat, viewportHeight: CGFloat) {
        self.viewportHeight = viewportHeight
        if distanceFromEnd >= Self.revealDistance {
            isAwayFromEnd = true
        } else if distanceFromEnd <= Self.hideDistance {
            isAwayFromEnd = false
        }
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
        viewportHeight = 0
        refresh()
    }

    private func refresh() {
        let next = isEnabled
            && isAwayFromEnd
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
                        tracker.jump?()
                    } label: {
                        face
                    }
                    .buttonStyle(TactilePillButtonStyle())
                    .fixedSize()
                    .accessibilityLabel(NaraCopy.scrollToEnd)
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
        return HStack(spacing: AgentFlowSpace.u1_5) {
            Image(systemName: "arrow.down")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .foregroundStyle(palette.fg3)
                .frame(width: AgentFlowComponentSize.iconMd, height: AgentFlowComponentSize.iconMd)
                .accessibilityHidden(true)
            Text(NaraCopy.scrollToEnd)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg)
                .lineLimit(1)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .frame(minHeight: Self.height)
        .background(
            Capsule(style: .circular).fill(
                (isDark ? palette.s2 : palette.s1).shadow(
                    .drop(
                        color: lift.shadowColor(isDark: isDark),
                        radius: lift.shadowRadius(isDark: isDark),
                        x: 0,
                        y: lift.shadowY()
                    )
                )
            )
        )
        .overlay(Capsule(style: .circular).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .frame(minHeight: AgentFlowLayout.controlMinHeight)
        .contentShape(Rectangle())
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
