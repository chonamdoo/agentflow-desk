import AgentFlowDesignSystem
import SwiftUI

struct ConversationUnavailableNotice: View {
    let retry: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            RefusalNoticeBanner(
                title: "대화를 새로 불러오지 못했어요",
                detail: "이 휴대폰에서 볼 수 없거나 없어진 대화예요."
            )
            Button("다시 확인", action: retry)
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("conversation-unavailable-retry")
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("conversation-unavailable")
    }
}
