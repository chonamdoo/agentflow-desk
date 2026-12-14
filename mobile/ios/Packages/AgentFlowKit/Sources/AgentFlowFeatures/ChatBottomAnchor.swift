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

    func makeUIView(context: Context) -> AnchorView {
        let view = AnchorView()
        view.lastSnapToken = snapToBottomToken
        view.isEnabled = isEnabled
        return view
    }

    func updateUIView(_ uiView: AnchorView, context: Context) {
        let becameEnabled = !uiView.isEnabled && isEnabled
        uiView.isEnabled = isEnabled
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
        var lastSnapToken = 0
        var isEnabled = true

        func snapToBottom() {
            guard isEnabled else { return }
            follow.snapToLatest()
            adjustAfterLayout()
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            var parent = superview
            while let view = parent, !(view is UIScrollView) {
                parent = view.superview
            }
            let next = window == nil ? nil : parent as? UIScrollView
            guard next !== scroll else { return }
            observations.removeAll()
            scroll = next
            guard let next else { return }
            observations = [
                next.observe(\.contentSize, options: [.new]) { [weak self] _, _ in
                    MainActor.assumeIsolated { self?.adjustAfterLayout() }
                },
                next.observe(\.bounds, options: [.old, .new]) { [weak self] _, change in
                    MainActor.assumeIsolated {
                        guard let self, let scroll = self.scroll else { return }
                        if change.oldValue?.size != change.newValue?.size {
                            self.adjustAfterLayout()
                        } else if self.isInteracting(scroll) {
                            self.follow.userScrolled(distanceFromBottom: self.bottom(scroll) - scroll.contentOffset.y)
                        }
                    }
                }
            ]
            adjustAfterLayout()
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
