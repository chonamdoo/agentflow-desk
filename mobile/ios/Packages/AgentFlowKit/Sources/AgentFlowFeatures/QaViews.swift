import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// Verdict pill matching `ios.html` `.qv` (with dashed unfilled outline for `"실행 미확인"`).
public struct QaVerdictBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    private let status: QaOverallStatus

    public init(status: QaOverallStatus) {
        self.status = status
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let tint = palette.color(for: status.tone)
        let textColor = status.isOpenVerdict ? palette.fg3 : palette.badgeTextColor(for: status.tone, isDark: isDark)

        HStack(spacing: 5) {
            Image(systemName: symbolName)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(status.isOpenVerdict ? palette.fg3 : tint)
            Text(status.labelKo)
                .font(AgentFlowFont.xxxs.weight(.bold))
                .foregroundStyle(textColor)
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 3)
        .background {
            if !status.isOpenVerdict {
                Capsule(style: .continuous).fill(tint.opacity(0.16))
            }
        }
        .overlay {
            if status.isOpenVerdict {
                Capsule(style: .continuous)
                    .strokeBorder(palette.fg.opacity(0.34), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            } else {
                Capsule(style: .continuous)
                    .strokeBorder(tint.opacity(0.40), lineWidth: 1)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("QA 판정 \(status.labelKo)")
    }

    private var symbolName: String {
        switch status {
        case .pass: return "checkmark.circle.fill"
        case .fail: return "xmark.circle.fill"
        case .blocked: return "minus.circle"
        case .unknown: return "questionmark.circle.dashed"
        case .queued: return "clock"
        }
    }
}

/// Mobile QA request list screen (`m-qa`).
public struct QaRequestListView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let qa: QaStore
    private let connection: ConnectionStore
    private let onOpenRequest: (QaRequest) -> Void
    private let onPair: () -> Void
    @State private var approvalSheetRequest: QaRequest?

    public init(
        qa: QaStore,
        connection: ConnectionStore,
        onOpenRequest: @escaping (QaRequest) -> Void,
        onPair: @escaping () -> Void
    ) {
        self.qa = qa
        self.connection = connection
        self.onOpenRequest = onOpenRequest
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = qa.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(QaListFilter.allCases, id: \.self) { filter in
                            FilterChip(
                                title: filter.labelKo,
                                count: state.count(for: filter),
                                isSelected: state.filter == filter
                            ) {
                                qa.send(.selectFilter(filter))
                            }
                        }
                    }
                }

                if !state.nodeOnline {
                    HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                        Image(systemName: "wifi.slash")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("QA 노드 오프라인")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                            Text("요청은 접수됩니다. 노드가 돌아와야 실행됩니다.")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg4)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(AgentFlowSpace.u3)
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                            .strokeBorder(palette.fg.opacity(0.28), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                    )
                }

                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "QA 요청 처리 실패", detail: error) {
                        qa.send(.clearError)
                    }
                }

                if connection.state.activeProfile == nil {
                    EmptyStateCard(
                        title: "연결된 Desk가 없습니다",
                        detail: "기기를 연결하면 모바일 QA 요청과 실행 결과를 확인할 수 있습니다.",
                        actionTitle: "기기 연결",
                        action: onPair
                    )
                } else if state.isLoading && state.requests.isEmpty {
                    ProgressView().frame(maxWidth: .infinity)
                } else if state.visibleRequests.isEmpty {
                    EmptyStateCard(
                        title: "표시할 QA 요청이 없습니다",
                        detail: "데스크톱에서 커밋과 suite를 고르면 여기에 표시됩니다."
                    )
                } else {
                    ForEach(state.visibleRequests) { request in
                        Button {
                            if request.state == .draft {
                                approvalSheetRequest = request
                            } else {
                                onOpenRequest(request)
                            }
                        } label: {
                            VStack(alignment: .leading, spacing: 6) {
                                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                    VStack(alignment: .leading, spacing: 3) {
                                        Text(request.cardKey)
                                            .font(AgentFlowFont.ui.weight(.semibold))
                                            .foregroundStyle(palette.fg)
                                        Text("\(request.shortCommitSha) · \(request.requiredPlatforms.map(\.rawValue).joined(separator: ", "))")
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.fg4)
                                    }
                                    Spacer(minLength: 0)
                                    if request.state == .draft {
                                        KindTag("승인 대기")
                                    }
                                }
                                HStack(spacing: 8) {
                                    QaVerdictBadge(status: request.overallVerdict)
                                    Text(request.suiteId)
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg3)
                                    Spacer(minLength: 0)
                                }
                            }
                            .padding(AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .agentFlowCard()
                        }
                        .buttonStyle(TactileCardButtonStyle())
                    }
                }

                QaDenyNotice(
                    icon: "desktopcomputer",
                    title: "여기서 새 요청을 만들지 않습니다",
                    detail: "커밋과 suite를 고르는 일은 데스크톱에서 합니다. 폰은 승인하고 결과를 봅니다."
                )
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable { qa.send(.load(projectId: nil, afRun: nil)) }
        .screenBackground(palette)
        .navigationTitle("모바일 QA")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
        .sheet(item: $approvalSheetRequest) { request in
            QaApprovalSheetView(
                request: request,
                qa: qa,
                onApprovedOpenDetail: { approved in
                    approvalSheetRequest = nil
                    onOpenRequest(approved)
                },
                onClose: { approvalSheetRequest = nil }
            )
            .presentationCornerRadius(AgentFlowRadius.xl2)
        }
        .onAppear {
            qa.send(.load(projectId: nil, afRun: nil))
        }
    }
}

/// Mobile QA approval sheet (`m-qaapprove`). Hides approval controls for `mobile:readonly`.
public struct QaApprovalSheetView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let request: QaRequest
    private let qa: QaStore
    private let onApprovedOpenDetail: (QaRequest) -> Void
    private let onClose: () -> Void

    public init(
        request: QaRequest,
        qa: QaStore,
        onApprovedOpenDetail: @escaping (QaRequest) -> Void,
        onClose: @escaping () -> Void
    ) {
        self.request = request
        self.qa = qa
        self.onApprovedOpenDetail = onApprovedOpenDetail
        self.onClose = onClose
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = qa.state
        let latest = state.requests.first { $0.requestId == request.requestId } ?? request

        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if let error = state.errorMessage {
                        RefusalNoticeBanner(title: "승인이 거절되었습니다", detail: error) {
                            qa.send(.clearError)
                        }
                    }

                    AuthoritySummaryCard(
                        summary: AuthoritySummary(
                            title: "모바일 QA 승인",
                            runId: latest.afRun,
                            sha256: latest.shortPayloadSha,
                            facts: [
                                AuthorityFact(label: "실행", value: "\(latest.afRun) · \(latest.cardKey)"),
                                AuthorityFact(label: "커밋", value: latest.shortCommitSha),
                                AuthorityFact(label: "Suite", value: "\(latest.suiteId) \(latest.suiteVersion)"),
                                AuthorityFact(label: "플랫폼", value: latest.requiredPlatforms.map(\.displayName).joined(separator: " · ")),
                                AuthorityFact(label: "요청 해시", value: latest.shortPayloadSha)
                            ]
                        )
                    )

                    if state.canApprove(latest) {
                        VStack(spacing: AgentFlowSpace.u2) {
                            Button(state.isSubmitting ? "승인 요청 중…" : "승인하고 실행") {
                                qa.send(.approve(latest))
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .disabled(state.isSubmitting)
                            .accessibilityIdentifier("qa-approve-button")

                            Button("닫기", action: onClose)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                        }
                        Text("생체 인증은 붙지 않습니다. 가상 기기에서 테스트를 돌리는 일이라 결제·삭제·자격 증명이 걸리지 않습니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    } else if !state.canMutate {
                        QaDenyNotice(
                            icon: "eye",
                            title: "보기 전용 프로필에서는 승인할 수 없습니다",
                            detail: "읽기 전용 프로필(mobile:readonly)에서는 승인·취소·다시 실행 버튼이 표시되지 않으며 서버도 403으로 거절합니다."
                        )
                    } else if latest.state != .draft {
                        Button("결과 보기") {
                            onApprovedOpenDetail(latest)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                    }

                    QaDenyNotice(
                        icon: "shield.lefthalf.filled",
                        title: "통과해도 병합·완료는 승인되지 않습니다",
                        detail: "모바일 QA 결과는 참고 검증이며 실제 작업 완료나 병합을 자동 승인하지 않습니다."
                    )
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .screenBackground(palette)
            .navigationTitle("모바일 QA 승인")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onClose)
                }
            }
            .onChange(of: latest.state) { _, newState in
                if newState == .approved {
                    onApprovedOpenDetail(latest)
                }
            }
        }
    }
}

/// Mobile QA platform result detail with attempt isolation, authenticated evidence, and real-device check row.
public struct QaResultDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let afRun: String
    private let requestId: String
    private let initialPlatform: QaPlatform?
    private let initialAttempt: Int?
    private let qa: QaStore
    private let loadArtifact: (String, QaPlatform, Int, QaArtifact) async throws -> Data

    public init(
        afRun: String,
        requestId: String,
        initialPlatform: QaPlatform? = nil,
        initialAttempt: Int? = nil,
        qa: QaStore,
        loadArtifact: @escaping (String, QaPlatform, Int, QaArtifact) async throws -> Data
    ) {
        self.afRun = afRun
        self.requestId = requestId
        self.initialPlatform = initialPlatform
        self.initialAttempt = initialAttempt
        self.qa = qa
        self.loadArtifact = loadArtifact
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = qa.state
        let request = state.requests.first { $0.requestId == requestId }

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "QA 작업 오류", detail: error) {
                        qa.send(.clearError)
                    }
                }

                if state.isLoading && request == nil {
                    ProgressView().frame(maxWidth: .infinity)
                } else if let request {
                    Text("\(request.afRun) · \(request.shortCommitSha) · \(request.suiteId) \(request.suiteVersion)")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg4)

                    overallCard(request, palette: palette)

                    ForEach(request.requiredPlatforms, id: \.self) { platform in
                        platformCard(request: request, platform: platform, state: state, palette: palette)
                    }

                    realDeviceManualSection(request: request, palette: palette)

                    QaDenyNotice(
                        icon: "lock.doc",
                        title: "증거는 세션이 있어야 열립니다",
                        detail: "캡처는 시각이 찍힌 고정 기록이며 자동으로 가려지지 않습니다. 시도(attempt)마다 증거가 분리됩니다."
                    )
                } else {
                    EmptyStateCard(
                        title: "QA 요청을 찾을 수 없습니다",
                        detail: "요청 \(requestId) 정보를 서버에서 가져오지 못했습니다."
                    )
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable {
            qa.send(.selectRequest(requestId: requestId, afRun: afRun, platform: initialPlatform, attempt: initialAttempt))
        }
        .screenBackground(palette)
        .navigationTitle("QA 결과")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .onAppear {
            qa.send(.selectRequest(requestId: requestId, afRun: afRun, platform: initialPlatform, attempt: initialAttempt))
        }
    }

    private func overallCard(_ request: QaRequest, palette: AgentFlowPalette) -> some View {
        let verdict = request.overallVerdict
        return HStack(spacing: AgentFlowSpace.u3) {
            QaVerdictBadge(status: verdict)
            VStack(alignment: .leading, spacing: 3) {
                Text(verdict.labelKo)
                    .font(AgentFlowFont.h2)
                    .foregroundStyle(palette.fg)
                Text("하나라도 통과가 아니면 전체 통과가 아닙니다")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: 0)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    @ViewBuilder
    private func platformCard(
        request: QaRequest,
        platform: QaPlatform,
        state: QaState,
        palette: AgentFlowPalette
    ) -> some View {
        let platformAttempts = request.attempts(for: platform)
        let displayed = state.displayedAttempt(for: request, platform: platform)
        let isOpen = displayed?.effectiveStatus.isOpenVerdict == true

        let cardContent = VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: platform.symbolName)
                    .foregroundStyle(palette.fg3)
                VStack(alignment: .leading, spacing: 2) {
                    Text(platform.displayName)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    if let device = displayed?.result?.deviceName {
                        let os = displayed?.result?.osVersion ?? ""
                        Text(os.isEmpty ? device : "\(device) · \(os)")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg4)
                    }
                }
                Spacer(minLength: 0)
                QaVerdictBadge(status: displayed?.effectiveStatus ?? .queued)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, 13)

            Rectangle().fill(palette.line).frame(height: 1)

            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if platformAttempts.count > 1 {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ForEach(platformAttempts) { attempt in
                                FilterChip(
                                    title: "attempt \(attempt.attempt)",
                                    isSelected: displayed?.attempt == attempt.attempt
                                ) {
                                    qa.send(.selectAttempt(platform: platform, attempt: attempt.attempt))
                                }
                            }
                        }
                    }
                }

                if let displayed {
                    if let cancelLabel = displayed.cancelStatusLabelKo(nodeOnline: state.nodeOnline) {
                        InlineNotice(
                            tone: .needs,
                            icon: state.nodeOnline ? "stop.circle" : "wifi.slash",
                            title: cancelLabel,
                            detail: "노드가 기기 프로세스를 끝내고 반납을 확인하기 전까지 취소 완료로 표시하지 않습니다."
                        )
                    }

                    if let result = displayed.result {
                        KeyValueCard(rows: resultRows(result))
                    }

                    let isolatedArtifacts = request.artifacts(for: platform, attempt: displayed.attempt)
                    if !isolatedArtifacts.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            Text("증거 — attempt \(displayed.attempt)")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 9) {
                                    ForEach(isolatedArtifacts) { artifact in
                                        QaArtifactCardView(
                                            requestId: request.requestId,
                                            platform: platform,
                                            attempt: displayed.attempt,
                                            artifact: artifact,
                                            isFailureFrame: displayed.effectiveStatus == .fail,
                                            loadArtifact: loadArtifact
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                if state.canMutate {
                    HStack(spacing: AgentFlowSpace.u2) {
                        if let displayed, state.canCancel(displayed) {
                            Button("취소") {
                                qa.send(.cancel(requestId: request.requestId, platform: platform, attempt: displayed.attempt))
                            }
                            .buttonStyle(DangerButtonStyle())
                            .disabled(state.isSubmitting)
                            .accessibilityIdentifier("qa-cancel-\(platform.rawValue)")
                        }
                        if state.canRerun(request) {
                            Button("다시 실행") {
                                qa.send(.rerun(requestId: request.requestId, platform: platform))
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(state.isSubmitting)
                            .accessibilityIdentifier("qa-rerun-\(platform.rawValue)")
                        }
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, 13)
        }
        .frame(maxWidth: .infinity, alignment: .leading)

        if isOpen {
            cardContent
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                        .strokeBorder(palette.fg.opacity(0.26), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
                )
        } else {
            cardContent
                .agentFlowCard(cornerRadius: AgentFlowRadius.lg, elevation: .lift1)
        }
    }

    private func resultRows(_ result: QaJobResult) -> [(String, String)] {
        let passCount = result.tests.filter { $0.status == .pass }.count
        var rows: [(String, String)] = [
            ("필수 테스트", "\(passCount) / \(result.requiredTestIds.count)"),
            ("빌드 커밋", String(result.builtCommitSha.prefix(7))),
            ("산출물 · 설치본", result.isBinaryBindingMatched ? "일치함" : "대조 안 됨")
        ]
        if let step = result.failedStep, !step.isEmpty {
            rows.append(("막힌 단계", step))
        }
        if let code = result.code, !code.isEmpty {
            rows.append(("사유 코드", code))
        }
        return rows
    }

    private func realDeviceManualSection(request: QaRequest, palette: AgentFlowPalette) -> some View {
        let checks = RealDeviceManualCheck.evaluateFromSimulatorAttempts(request.attempts)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: RealDeviceManualCheck.manualRequiredBannerText)
            VStack(spacing: 0) {
                ForEach(Array(checks.enumerated()), id: \.element.id) { index, check in
                    HStack(spacing: AgentFlowSpace.u2) {
                        Image(systemName: "hand.raised")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(palette.needs)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(check.titleKo)
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg)
                            Text(check.statusLabelKo)
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                        }
                        Spacer(minLength: 0)
                        KindTag("수동 확인")
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: 50)
                    if index < checks.count - 1 {
                        Rectangle().fill(palette.line).frame(height: 1)
                    }
                }
            }
            .agentFlowCard()
        }
    }
}

/// Readonly/deny boundary notice matching `ios.html` `.m-deny` (`failed` 11% tint + 32% border, `r-md`).
private struct QaDenyNotice: View {
    @Environment(\.colorScheme) private var colorScheme
    let icon: String
    let title: String
    let detail: String

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: icon)
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(palette.failed)
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(palette.fg)
                Text(detail)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 13)
        .padding(.vertical, 11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.failed.opacity(0.11)))
        .overlay(shape.strokeBorder(palette.failed.opacity(0.32), lineWidth: 1))
    }
}

private struct QaArtifactCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    let requestId: String
    let platform: QaPlatform
    let attempt: Int
    let artifact: QaArtifact
    let isFailureFrame: Bool
    let loadArtifact: (String, QaPlatform, Int, QaArtifact) async throws -> Data
    @State private var phase: Phase = .loading

    private enum Phase {
        case loading
        case image(Image)
        case textPreview(String)
        case failed(String)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let frameShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let frameStroke = isFailureFrame ? palette.failed.opacity(0.52) : palette.line2
        VStack(alignment: .leading, spacing: 6) {
            Group {
                switch phase {
                case .loading:
                    ProgressView().frame(width: 92, height: 164)
                case .image(let image):
                    image
                        .resizable()
                        .scaledToFill()
                        .frame(width: 92, height: 164)
                        .clipped()
                case .textPreview(let summary):
                    Text(summary)
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(7)
                        .padding(6)
                        .frame(width: 92, height: 164, alignment: .topLeading)
                case .failed(let message):
                    VStack(spacing: 4) {
                        Image(systemName: "exclamationmark.triangle").foregroundStyle(palette.failed)
                        Text(message)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .multilineTextAlignment(.center)
                    }
                    .padding(6)
                    .frame(width: 92, height: 164)
                }
            }
            .background(frameShape.fill(palette.sunk))
            .clipShape(frameShape)
            .overlay(frameShape.strokeBorder(frameStroke, lineWidth: 1))

            Text(artifact.artifactId)
                .font(AgentFlowFont.monoXxs)
                .foregroundStyle(palette.fg3)
                .lineLimit(1)
                .frame(maxWidth: 92, alignment: .leading)
            Text(artifact.shaPrefix)
                .font(AgentFlowFont.monoXxs)
                .foregroundStyle(palette.fg4)
        }
        .task(id: "\(requestId):\(platform.rawValue):\(attempt):\(artifact.artifactId)") {
            do {
                let data = try await loadArtifact(requestId, platform, attempt, artifact)
                if artifact.isImage, let img = Self.image(from: data) {
                    phase = .image(img)
                } else {
                    let preview = String(data: data.prefix(240), encoding: .utf8) ?? "\(data.count) bytes"
                    phase = .textPreview(preview)
                }
            } catch {
                phase = .failed(error.localizedDescription)
            }
        }
    }

    private static func image(from data: Data) -> Image? {
        #if canImport(UIKit)
        return UIImage(data: data).map { Image(uiImage: $0) }
        #elseif canImport(AppKit)
        return NSImage(data: data).map { Image(nsImage: $0) }
        #else
        return nil
        #endif
    }
}
