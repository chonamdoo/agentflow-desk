import AgentFlowDomain
import SwiftUI

public struct GlobalHaltView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: GlobalHaltState
    private let hasNoComputer: Bool
    private let onIntent: (GlobalHaltIntent) -> Void

    @State private var engageReason: String = ""
    @State private var confirmingIntent = false
    @State private var diagnosticsExpanded = false

    public init(state: GlobalHaltState, hasNoComputer: Bool = false, onIntent: @escaping (GlobalHaltIntent) -> Void) {
        self.state = state
        self.hasNoComputer = hasNoComputer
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
                        VStack(spacing: AgentFlowSpace.u3) {
                            BotCharacterView(seed: "global-halt", state: .estopped, size: 76, groundColor: palette.bg)
                            Text("캐릭터의 빈 눈이 정지 상태를 보여 줍니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .multilineTextAlignment(.center)
                        }
                        Spacer()
                    }
                    .padding(.vertical, AgentFlowSpace.u2)
                    resumeChecklistCard(palette: palette)
                    releaseSection(palette: palette)
                } else {
                    engageSection(palette: palette)
                }

                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "처리하지 못했습니다", detail: error)
                }
                if let error = state.statusError {
                    RefusalNoticeBanner(title: "정지 상태를 확인하지 못했습니다", detail: error)
                }

                InlineNotice(
                    tone: .failed,
                    icon: "info.circle",
                    title: "안전 경계",
                    detail: "전체 정지는 진행 중인 코딩 작업을 직접 끝내지 않습니다. 코딩 작업은 해당 프로젝트의 작업 상세에서 직접 끝내 주세요."
                )

                if state.statusKnown {
                    DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text("정지 상태: \(state.estop.active ? "활성" : "비활성")")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg2)
                            Text("정책 세대: \(state.estop.estopEpoch)")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg2)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, AgentFlowSpace.u1)
                    } label: {
                        Text(UserFacingCopy.diagnosticsSectionTitle)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .tint(palette.fg3)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .background(palette.bg.ignoresSafeArea())
        .navigationTitle("전체 정지")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(palette.bg, for: .navigationBar)
        .toolbarBackground(.visible, for: .navigationBar)
        #endif
        .alert("전체 정지를 해제할까요?", isPresented: $confirmingIntent) {
            Button("멈춤 해제 진행") {
                onIntent(.beginReleaseStep1)
                onIntent(.advanceReleaseStep2)
            }
            Button("취소", role: .cancel) {}
        } message: {
            Text("해제하면 봇 대화와 예약 실행이 다시 켜집니다.")
        }
    }

    private func unknownSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("전체 정지 상태를 아직 모릅니다")
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
            Text(unknownReason)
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

    private var unknownReason: String {
        if hasNoComputer { return "연결된 컴퓨터가 없습니다. 컴퓨터를 연결하면 정지 상태를 확인합니다." }
        if state.statusError == nil { return "호스트에 상태를 묻는 중입니다." }
        return "호스트가 응답하기 전에는 멈춤 여부를 알 수 없습니다. 연결을 확인하고 다시 시도해 주세요."
    }

    private func activeBanner(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: "exclamationmark.triangle.fill")
                Text("멈춤 고정됨")
            }
            .font(AgentFlowFont.xxs.weight(.bold))
            .foregroundStyle(palette.failed)
            Text("전체 정지 중")
                .font(AgentFlowFont.h2)
                .foregroundStyle(palette.fg)
            Text("모든 봇 대화와 예약 실행, 외부 연결이 멈췄습니다. 대기 중이던 확인 요청은 모두 취소됐습니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            if let reason = state.estop.reason, !reason.isEmpty {
                Text("사유: \(reason)")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
        .padding(AgentFlowLegacySpace.v15)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(
            cornerRadius: AgentFlowRadius.xl,
            elevation: .lift1,
            borderColor: palette.failed.opacity(0.46),
            tintColor: palette.failed.opacity(0.10)
        )
    }

    private func engageSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("전체 정지는 모든 봇의 응답·예약 실행·외부 연결을 즉시 멈춥니다. 해제는 2단계 Face ID 확인을 거칩니다.")
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg2)
            Text("사유 (기록용)")
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
            TextField("사유 (선택)", text: $engageReason)
                .textFieldStyle(.plain)
                .padding(AgentFlowSpace.u2_5)
                .frame(minHeight: 44)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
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

    private func resumeChecklistCard(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("다시 켜면 재개되는 항목")
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
            ForEach(["예약 루틴", "봇 복구 단계", "자동 알림 대기열"], id: \.self) { item in
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "checkmark.circle")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                        .foregroundStyle(palette.ember)
                    Text(item)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
            }
            Text("조회와 승인은 지금도 됩니다. 자동 실행만 멈춰 있습니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .padding(.top, AgentFlowSpace.u0_5)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func releaseSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("멈춤 해제 2단계")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)

            Button {
                confirmingIntent = true
            } label: {
                HStack {
                    if state.releaseStep == .step2Biometric { Image(systemName: "checkmark") }
                    Text("1단계: 멈춤 해제 확인")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(state.releaseStep == .step2Biometric || state.isSubmitting)

            if state.releaseStep == .step2Biometric {
                Button { onIntent(.cancelRelease) } label: {
                    Text("1단계 취소").frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(state.isSubmitting)
                .accessibilityIdentifier("halt-release-cancel")
            }

            Button {
                onIntent(.confirmRelease)
            } label: {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: "faceid")
                    Text(state.isSubmitting ? "확인 중" : "2단계: Face ID로 전체 정지 해제")
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(DangerButtonStyle())
            .disabled(state.releaseStep != .step2Biometric || state.isSubmitting)

            Text("모바일에서는 Face ID 확인으로만 해제됩니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
    }
}
