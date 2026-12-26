import SwiftUI

struct ChatScrollFollow {
    private(set) var followsLatest = true

    mutating func userScrolled(distanceFromBottom: CGFloat) {
        followsLatest = distanceFromBottom <= 2
    }

    mutating func snapToLatest() {
        followsLatest = true
    }

    func shouldFollow(isInteracting: Bool) -> Bool {
        followsLatest && !isInteracting
    }
}

#if os(iOS)
struct ChatBottomAnchor: UIViewRepresentable {
    var snapToBottomToken: Int = 0
    var isEnabled: Bool = true
    var tracker: ScrollToEndTracker?

    func makeUIView(context: Context) -> AnchorView {
        let view = AnchorView()
        view.lastSnapToken = snapToBottomToken
        view.isEnabled = isEnabled
        view.attach(tracker)
        return view
    }

    func updateUIView(_ uiView: AnchorView, context: Context) {
        let becameEnabled = !uiView.isEnabled && isEnabled
        uiView.isEnabled = isEnabled
        uiView.attach(tracker)
        if isEnabled && (becameEnabled || uiView.lastSnapToken != snapToBottomToken) {
            uiView.lastSnapToken = snapToBottomToken
            uiView.snapToBottom()
        } else if !isEnabled {
            uiView.lastSnapToken = snapToBottomToken
        }
    }

    final class AnchorView: UIView {
        private weak var scroll: UIScrollView?
        private var observations: [NSKeyValueObservation] = []
        private var follow = ChatScrollFollow()
        private weak var tracker: ScrollToEndTracker?
        var lastSnapToken = 0
        var isEnabled = true

        func snapToBottom() {
            guard isEnabled else { return }
            follow.snapToLatest()
            adjustAfterLayout()
        }

        func attach(_ next: ScrollToEndTracker?) {
            guard next !== tracker else { return }
            tracker = next
            next?.jump = { [weak self] in self?.scrollToEnd() }
            reportPosition()
        }

        private func scrollToEnd() {
            guard let scroll else { return }
            follow.snapToLatest()
            scroll.setContentOffset(scroll.contentOffset, animated: false)
            scroll.setContentOffset(
                CGPoint(x: scroll.contentOffset.x, y: bottom(scroll)),
                animated: !UIAccessibility.isReduceMotionEnabled
            )
        }

        private func reportPosition() {
            DispatchQueue.main.async { [weak self] in
                guard let self, let scroll = self.scroll else { return }
                let insets = scroll.adjustedContentInset
                self.tracker?.scrolled(
                    distanceFromEnd: self.bottom(scroll) - scroll.contentOffset.y,
                    viewportHeight: scroll.bounds.height - insets.top - insets.bottom
                )
            }
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            var parent = superview
            while let view = parent, !(view is UIScrollView) {
                parent = view.superview
            }
            let next = window == nil ? nil : parent as? UIScrollView
            guard next !== scroll else {
                if next == nil {
                    tracker?.jump = nil
                    tracker?.reset()
                }
                return
            }
            observations.removeAll()
            scroll = next
            guard let next else {
                tracker?.jump = nil
                tracker?.reset()
                return
            }
            tracker?.jump = { [weak self] in self?.scrollToEnd() }
            observations = [
                next.observe(\.contentSize, options: [.new]) { [weak self] _, _ in
                    MainActor.assumeIsolated {
                        self?.adjustAfterLayout()
                        self?.reportPosition()
                    }
                },
                next.observe(\.bounds, options: [.old, .new]) { [weak self] _, change in
                    MainActor.assumeIsolated {
                        guard let self, let scroll = self.scroll else { return }
                        if change.oldValue?.size != change.newValue?.size {
                            self.adjustAfterLayout()
                        } else if self.isInteracting(scroll) {
                            self.follow.userScrolled(distanceFromBottom: self.bottom(scroll) - scroll.contentOffset.y)
                        }
                        self.reportPosition()
                    }
                }
            ]
            adjustAfterLayout()
            reportPosition()
        }

        private func bottom(_ scroll: UIScrollView) -> CGFloat {
            max(-scroll.adjustedContentInset.top,
                scroll.contentSize.height + scroll.adjustedContentInset.bottom - scroll.bounds.height)
        }

        private func isInteracting(_ scroll: UIScrollView) -> Bool {
            scroll.isTracking || scroll.isDragging || scroll.isDecelerating
        }

        private func adjustAfterLayout() {
            DispatchQueue.main.async { [weak self] in
                guard let self, self.isEnabled, let scroll = self.scroll, self.follow.shouldFollow(isInteracting: self.isInteracting(scroll)) else { return }
                let target = self.bottom(scroll)
                if abs(scroll.contentOffset.y - target) > 0.5 {
                    scroll.setContentOffset(CGPoint(x: scroll.contentOffset.x, y: target), animated: false)
                }
            }
        }
    }
}
#endif
