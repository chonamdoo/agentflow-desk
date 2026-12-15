import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// Persistent top banner for Cloud Desk `boot-hold` and `quarantine`/`adopting` host modes.
public struct HostModeBannerView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: HostModeState
    private let onResume: () -> Void
    private let onOpenDetail: () -> Void

    public init(
        state: HostModeState,
        onResume: @escaping () -> Void,
        onOpenDetail: @escaping () -> Void
    ) {
        self.state = state
        self.onResume = onResume
        self.onOpenDetail = onOpenDetail
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if state.showsBootHoldBanner {
            HStack(spacing: AgentFlowSpace.u2) {
                Button(action: onOpenDetail) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text("재개 대기 · 재부팅 뒤 멈춰 있습니다")
                            .font(AgentFlowFont.xxs.weight(.bold))
                            .foregroundStyle(palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark))
                        Text("조회와 승인은 지금도 됩니다. 자동 실행만 멈춰 있습니다.")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg2)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .buttonStyle(.plain)

                if state.canShowResumeButton {
                    let isDark = colorScheme == .dark
                    Button(action: onResume) {
                        Text(state.isResuming ? "재개 중…" : "재개")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.actionInk)
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(minHeight: 36)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(
                                        palette.action
                                            .opacity(state.isResuming ? 0.36 : 1.0)
                                            .shadow(
                                                .drop(
                                                    color: AgentFlowElevation.lift1.shadowColor(isDark: isDark),
                                                    radius: AgentFlowElevation.lift1.shadowRadius(isDark: isDark),
                                                    x: 0,
                                                    y: AgentFlowElevation.lift1.shadowY()
                                                )
                                            )
                                    )
                            )
                    }
                    .buttonStyle(TactilePillButtonStyle())
                    .disabled(state.isResuming)
                    .accessibilityIdentifier("host-boot-hold-resume-button")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(palette.needs.opacity(0.11))
            .overlay(alignment: .bottom) {
                Rectangle().fill(palette.needs.opacity(0.36)).frame(height: 1)
            }
        } else if state.showsQuarantineNotice {
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                Image(systemName: "lock.shield")
                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                    .foregroundStyle(palette.failed)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(state.status?.mode == .adopting ? "복원 진행 중 · Serve 오프라인" : "격리됨 · Serve 오프라인")
                        .font(AgentFlowFont.xxs.weight(.bold))
                        .foregroundStyle(palette.failed)
                    Text("데이터 볼륨 결속이 확인될 때까지 서버와 모바일 연결이 꺼져 있습니다. VM에서 복원 절차를 완료해 주세요.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg2)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(palette.failed.opacity(0.10))
            .overlay(alignment: .bottom) {
                Rectangle().fill(palette.failed.opacity(0.34)).frame(height: 1)
            }
        } else if state.showsRemoteAlive {
            Button(action: onOpenDetail) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "wifi.exclamationmark")
                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                        .foregroundStyle(palette.done)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text("데스크톱만 끊겼습니다 · 폰·QA 노드 연결됨")
                            .font(AgentFlowFont.xxs.weight(.bold))
                            .foregroundStyle(palette.fg)
                        Text("VM과 돌던 작업은 계속됩니다. 승인도 지금 됩니다.")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u2)
                .background(palette.done.opacity(0.09))
                .overlay(alignment: .bottom) {
                    Rectangle().fill(palette.done.opacity(0.30)).frame(height: 1)
                }
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("host-remote-alive-banner")
        }
    }
}

/// Remote status card when only the Mac desktop tunnel is disconnected (`m-remote-alive`).
public struct RemoteAliveCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let qaNodeOnline: Bool
    private let pendingApprovals: [ApprovalRequest]
    private let onOpenApproval: ((String) -> Void)?

    public init(
        qaNodeOnline: Bool = true,
        pendingApprovals: [ApprovalRequest] = [],
        onOpenApproval: ((String) -> Void)? = nil
    ) {
        self.qaNodeOnline = qaNodeOnline
        self.pendingApprovals = pendingApprovals
        self.onOpenApproval = onOpenApproval
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rows: [(title: String, status: String, active: Bool)] = [
            ("VM과 돌던 작업", "영향 없음", true),
            ("폰", "연결됨", true),
            ("QA 노드", qaNodeOnline ? "연결됨" : "오프라인", qaNodeOnline),
            ("Mac 데스크톱", "끊김", false)
        ]

        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "info.circle")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                    Text("데스크톱만 끊겼습니다")
                        .font(AgentFlowFont.xxxs.weight(.bold))
                        .foregroundStyle(palette.fg3)
                    Spacer(minLength: 0)
                    KindTag("연결됨")
                }

                Text("터널이 끊겨 Mac 화면은 닿지 않습니다. 폰은 다른 길로 붙어 있어서 계속 보이고 승인도 됩니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)

                VStack(spacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                        HStack(spacing: AgentFlowSpace.u2) {
                            Circle()
                                .fill(row.active ? palette.done : palette.fg4)
                                .frame(width: 7, height: 7)
                            Text(row.title)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            Text(row.status)
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(row.active ? palette.done : palette.fg4)
                        }
                        .padding(.vertical, AgentFlowSpace.u2)
                        if index < rows.count - 1 {
                            Rectangle().fill(palette.line).frame(height: 1)
                        }
                    }
                }
            }
            .padding(AgentFlowLegacySpace.v15)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()

            SectionHeading(text: "지금 나를 기다리는 것")
            if pendingApprovals.isEmpty {
                EmptyStateCard(
                    title: "대기 중인 승인이 없습니다",
                    detail: "새 승인 요청이 도착하면 터널이 끊겨 있어도 폰에서 바로 확인할 수 있습니다."
                )
            } else {
                VStack(spacing: AgentFlowSpace.u2) {
                    ForEach(pendingApprovals) { approval in
                        Button {
                            onOpenApproval?(approval.id)
                        } label: {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Image(systemName: "exclamationmark.circle.fill")
                                    .font(.system(size: AgentFlowTypeSize.ui, weight: .semibold))
                                    .foregroundStyle(palette.needs)
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                    Text(approval.title)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                    Text(approval.botName)
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.fg3)
                                }
                                Spacer(minLength: 0)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                                    .foregroundStyle(palette.fg4)
                            }
                            .padding(AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .agentFlowCard()
                        }
                        .buttonStyle(TactileCardButtonStyle())
                    }
                }
            }

            InlineNotice(
                tone: .failed,
                icon: "lock",
                title: "폰으로 터널을 고칠 수는 없습니다",
                detail: "데스크톱 붙기는 그 기계에서 다시 해야 합니다. 폰은 보고 승인하는 길이에요."
            )
        }
    }
}

/// Full Cloud Desk `boot-hold` resume screen (`m-remote-resume`) and `m-remote-alive`.
public struct HostModeResumeDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let hostMode: HostModeStore
    private let hostLabel: String
    private let qaNodeOnline: Bool
    private let pendingApprovals: [ApprovalRequest]
    private let onOpenApproval: ((String) -> Void)?
    private let onDismiss: () -> Void

    public init(
        hostMode: HostModeStore,
        hostLabel: String,
        qaNodeOnline: Bool = true,
        pendingApprovals: [ApprovalRequest] = [],
        onOpenApproval: ((String) -> Void)? = nil,
        onDismiss: @escaping () -> Void
    ) {
        self.hostMode = hostMode
        self.hostLabel = hostLabel
        self.qaNodeOnline = qaNodeOnline
        self.pendingApprovals = pendingApprovals
        self.onOpenApproval = onOpenApproval
        self.onDismiss = onDismiss
    }

    private static let resumeItems: [(title: String, detail: String)] = [
        ("봇 플랫폼 복구", "단계를 다시 대기열에"),
        ("미디어 복구", "바깥 서비스에 되묻기"),
        ("봇 트리거 큐", "봇 실행 진행"),
        ("루틴 및 QA 배정", "대기 중인 작업 배정 재개")
    ]

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = hostMode.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "호스트 요청이 거절되었습니다", detail: error) {
                        hostMode.send(.clearNotice)
                    }
                }
                if state.restartingNotice {
                    InlineNotice(
                        tone: .done,
                        icon: "arrow.triangle.2.circlepath",
                        title: "호스트 재개를 접수했습니다",
                        detail: "서버가 정상 모드로 다시 뜹니다. 이 폰 세션은 그대로 남습니다."
                    )
                }

                if state.showsRemoteAlive {
                    RemoteAliveCardView(
                        qaNodeOnline: state.status?.qaNodeOnline ?? qaNodeOnline,
                        pendingApprovals: pendingApprovals,
                        onOpenApproval: onOpenApproval
                    )
                }

                if state.status?.mode == .bootHold || !state.showsRemoteAlive {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text(state.status?.mode.labelKo ?? "재개 대기")
                            .font(AgentFlowFont.xxxs.weight(.bold))
                            .foregroundStyle(palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark))
                        Text("재부팅 뒤 멈춰 있습니다")
                            .font(AgentFlowFont.title)
                            .foregroundStyle(palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark))
                        Text("조회와 승인은 지금도 됩니다. 저절로 움직이는 것만 멈춰 있어요 — 루틴, 봇 복구, 대기 작업 배정.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                    }
                    .padding(AgentFlowLegacySpace.v15)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard(
                        cornerRadius: AgentFlowRadius.xl,
                        elevation: .lift1,
                        borderColor: palette.needs.opacity(0.44),
                        tintColor: palette.needs.opacity(0.09)
                    )

                    SectionHeading(text: "재개하면 돌아오는 것")
                    VStack(spacing: 0) {
                        ForEach(Array(Self.resumeItems.enumerated()), id: \.offset) { index, item in
                            HStack(spacing: AgentFlowSpace.u3) {
                                Image(systemName: "play.circle")
                                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                                    .foregroundStyle(palette.needs)
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                    Text(item.title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                                    Text(item.detail).font(AgentFlowFont.xxxs).foregroundStyle(palette.fg4)
                                }
                                Spacer(minLength: 0)
                            }
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(minHeight: 48)
                            if index < Self.resumeItems.count - 1 {
                                Rectangle().fill(palette.line).frame(height: 1)
                            }
                        }
                    }
                    .agentFlowCard()

                    if state.canShowResumeButton {
                        VStack(spacing: AgentFlowSpace.u2) {
                            Button(state.isResuming ? "재개 요청 중…" : "재개") {
                                hostMode.send(.resume)
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .disabled(state.isResuming)

                            Button("그대로 두기", action: onDismiss)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                        }
                        Text("재개하면 서버가 다시 뜹니다. 데스크톱은 붙기를 처음부터 다시 하고, 이 폰 세션은 그대로 남습니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    } else if state.sessionScope == .readonly {
                        InlineNotice(
                            tone: .refusal,
                            icon: "eye",
                            title: "보기 전용 프로필에서는 재개할 수 없습니다",
                            detail: "소유자 권한(mobile:standard)으로 연결된 기기나 데스크톱에서만 재개할 수 있습니다."
                        )
                    }

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("오류가 아닙니다")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        Text("재부팅하면 늘 여기로 옵니다. 복원한 디스크가 스스로 어제 일을 이어 하는 걸 막는 장치예요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle(hostLabel)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}

/// Stop/abort handoff view honoring exit code 75 (`remote_unreachable`) without optimistic claims.
public struct RemoteStopHandoffView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let runId: String
    private let exitCode: Int?
    private let onOpenGlobalHalt: () -> Void

    public init(runId: String, exitCode: Int? = nil, onOpenGlobalHalt: @escaping () -> Void) {
        self.runId = runId
        self.exitCode = exitCode
        self.onOpenGlobalHalt = onOpenGlobalHalt
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let exitCode {
                    let banner = RemoteStopHandoffCopy.banner(forExitCode: exitCode)
                    InlineNotice(
                        tone: banner.tone,
                        icon: exitCode == AfExitCode.remoteUnreachable.rawValue ? "wifi.exclamationmark" : "info.circle",
                        title: banner.title,
                        detail: banner.detail
                    )
                }

                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("아직 멈추지 않았습니다")
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.badgeTextColor(for: .needs, isDark: colorScheme == .dark))
                    Text("넘긴 것은 의사이지 중단이 아닙니다. 데스크톱이나 터미널에서 실제로 접수해야 섭니다. 그때까지 세션은 그대로 돕니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                    Text("대상 실행: \(runId)")
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg3)
                }
                .padding(AgentFlowLegacySpace.v15)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard(
                    cornerRadius: AgentFlowRadius.xl,
                    elevation: .lift1,
                    borderColor: palette.needs.opacity(0.46),
                    tintColor: palette.needs.opacity(0.10)
                )

                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("전부 멈추기 — 전체 봇 멈춤")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.failed)
                    Text("전 봇의 턴과 루틴이 서고 대기 중인 승인이 전량 폐기됩니다. 세션 하나 때문에 누를 자리가 아닙니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                    Button("전체 봇 멈춤 화면 열기", action: onOpenGlobalHalt)
                        .buttonStyle(DangerButtonStyle())
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard(borderColor: palette.failed.opacity(0.40))
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("중단 안내")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}
