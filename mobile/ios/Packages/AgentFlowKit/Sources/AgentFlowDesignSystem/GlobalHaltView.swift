import AgentFlowDomain
import SwiftUI

/// 전체 정지: pressed-and-locked while active, released in two steps (intent, then Face ID).
public struct GlobalHaltView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: GlobalHaltState
    private let onIntent: (GlobalHaltIntent) -> Void

    @State private var engageReason: String = ""
    @State private var confirmingIntent = false

    public init(state: GlobalHaltState, onIntent: @escaping (GlobalHaltIntent) -> Void) {
        self.state = state
        self.onIntent = onIntent
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                if !state.statusKnown {
                    unknownSection(palette: palette)
                } else if state.estop.active {
                    activeBanner(palette: palette)
                    HStack {
                        Spacer()
                        VStack(spacing: 8) {
                            BotCharacterView(seed: "global-halt", state: .estopped, size: 88)
                            Text("캐릭터의 빈 눈이 정지 상태를 보여 줍니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Spacer()
                    }
                    releaseSection(palette: palette)
                } else {
                    engageSection(palette: palette)
                }

                if let error = state.errorMessage {
                    RefusalNoticeBanner(
                        title: state.statusKnown ? "처리하지 못했습니다" : "정지 상태를 확인하지 못했습니다",
                        detail: error
                    )
                }

                InlineNotice(
                    tone: .failed,
                    icon: "info.circle",
                    title: "안전 경계",
                    detail: "전체 정지는 실행 중인 작업을 직접 멈추지 않습니다. 코딩 중단은 af abort로만 합니다."
                )
            }
            .padding(AgentFlowSpace.u4)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("전체 정지")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .confirmationDialog("전체 정지를 해제할까요?", isPresented: $confirmingIntent, titleVisibility: .visible) {
            Button("해제 진행") {
                onIntent(.beginReleaseStep1)
                onIntent(.advanceReleaseStep2)
            }
            Button("취소", role: .cancel) {}
        } message: {
            Text("해제하면 봇 턴과 루틴 디스패치가 다시 시작됩니다.")
        }
    }

    /// Before the first server answer the state is unknown; never offer a normal engage UI then.
    private func unknownSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("전체 정지 상태를 아직 모릅니다")
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
            Text(state.errorMessage == nil ? "호스트에 상태를 묻는 중입니다." : "호스트가 응답하기 전에는 정지 여부를 알 수 없습니다. 연결을 확인하고 다시 시도해 주세요.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            Button { onIntent(.refresh) } label: {
                Text("다시 확인").frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .accessibilityIdentifier("halt-recheck")
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func activeBanner(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "exclamationmark.triangle.fill")
                Text("정지 고정됨")
            }
            .font(AgentFlowFont.xxs.weight(.bold))
            .foregroundStyle(palette.failed)
            Text("전체 정지 중")
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
            Text("전 봇 턴과 브로커 토큰, 루틴 디스패치가 중단됐습니다. 대기 중이던 승인과 티켓은 모두 폐기됐습니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            if let reason = state.estop.reason, !reason.isEmpty {
                Text("epoch \(state.estop.estopEpoch) · \(reason)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).fill(palette.failed.opacity(0.10)))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).strokeBorder(palette.failed.opacity(0.4), lineWidth: 1))
    }

    private func engageSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("전체 정지는 모든 봇 턴과 브로커 토큰, 루틴 디스패치를 즉시 멈춥니다. 해제는 2단계 생체 인증을 거칩니다.")
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg2)
            Text("사유 (원장에 기록)")
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
            TextField("사유 (선택)", text: $engageReason)
                .textFieldStyle(.plain)
                .padding(10)
                .frame(minHeight: 44)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                .foregroundStyle(palette.fg)

            Button {
                onIntent(.engage(reason: engageReason))
            } label: {
                HStack {
                    Image(systemName: "stop.fill")
                    Text(state.isSubmitting ? "정지 요청 중" : "전체 정지")
                }
                .font(AgentFlowFont.ui.weight(.bold))
                .foregroundStyle(.white)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.failed))
            }
            .buttonStyle(.plain)
            .disabled(state.isSubmitting)
        }
        .padding(AgentFlowSpace.u4)
        .agentFlowCard()
    }

    private func releaseSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("해제 2단계")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)

            Button {
                confirmingIntent = true
            } label: {
                HStack {
                    if state.releaseStep == .step2Biometric { Image(systemName: "checkmark") }
                    Text("1단계: 해제할지 확인")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(state.releaseStep == .step2Biometric || state.isSubmitting)

            Button {
                onIntent(.confirmRelease)
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "faceid")
                    Text(state.isSubmitting ? "확인 중" : "2단계: Face ID로 해제")
                }
                .font(AgentFlowFont.ui.weight(.bold))
                .foregroundStyle(palette.failed)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.failed.opacity(0.12)))
                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.failed.opacity(0.4), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .disabled(state.releaseStep != .step2Biometric || state.isSubmitting)
            .opacity(state.releaseStep == .step2Biometric ? 1 : 0.45)

            Text("모바일에서는 생체 인증으로만 해제됩니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
    }
}
