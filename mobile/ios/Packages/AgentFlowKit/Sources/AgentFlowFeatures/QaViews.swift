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

        HStack(spacing: AgentFlowLegacySpace.v5) {
            Image(systemName: symbolName)
                .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .semibold))
                .foregroundStyle(status.isOpenVerdict ? palette.fg3 : tint)
            Text(status.labelKo)
                .font(AgentFlowFont.xxxs.weight(.bold))
                .foregroundStyle(textColor)
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.horizontal, AgentFlowLegacySpace.v9)
        .padding(.vertical, AgentFlowLegacySpace.v3)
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
                    .strokeBorder(tint.opacity(0.40), lineWidth: AgentFlowBorder.hairline)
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
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let qa: QaStore
    private let connection: ConnectionStore
    private let onOpenRequest: (QaRequest) -> Void
    private let onPair: () -> Void
    @State private var approvalSheetRequest: QaRequest?
    @State private var lastApprovalSheetId: String?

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
        let showingResults = state.filter == .results
        let requests = state.visibleRequests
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
                    QaNodeOfflineBanner()
                }

                if !showingResults && !state.nodes.isEmpty {
                    QaNodesSummaryCard(nodes: state.nodes)
                }

                if let error = state.errorMessage {
                    NaraNote(
                        message: "QA 요청 처리 실패",
                        reason: error,
                        tone: .failed,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { qa.send(.clearError) }
                    )
                }

                if connection.state.activeProfile == nil {
                    NaraNote(
                        message: "연결된 Nara가 없습니다",
                        reason: "기기를 연결하면 모바일 QA 요청과 실행 결과를 확인할 수 있습니다.",
                        tone: .neutral,
                        actionTitle: "기기 연결",
                        onAction: onPair
                    )
                } else if state.isLoading && requests.isEmpty {
                    ProgressView().frame(maxWidth: .infinity)
                } else if showingResults && requests.isEmpty {
                    if state.errorMessage == nil {
                        NaraNote(
                            message: "실행 결과가 없습니다",
                            reason: "테스트를 실행하면 기기별 결과를 표시합니다.",
                            tone: .neutral
                        )
                    }
                } else if requests.isEmpty {
                    NaraNote(
                        message: "표시할 QA 요청이 없습니다",
                        reason: "데스크톱에서 커밋과 suite를 고르면 여기에 표시됩니다.",
                        tone: .neutral
                    )
                } else {
                    ForEach(requests) { request in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            Button {
                                if request.state == .draft && !request.isDiscarded {
                                    if NaraSheetSlotHelper.acquire(id: "qa-approval-\(request.requestId)", coordinator: sheetCoordinator) {
                                        approvalSheetRequest = request
                                    }
                                } else {
                                    onOpenRequest(request)
                                }
                            } label: {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                    HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                        VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                                            Text(request.cardKey)
                                                .font(AgentFlowFont.ui.weight(.semibold))
                                                .foregroundStyle(palette.fg)
                                            Text("\(request.shortCommitSha) · \(request.requiredPlatforms.map(\.rawValue).joined(separator: ", "))")
                                                .font(AgentFlowFont.monoXxs)
                                                .foregroundStyle(palette.fg4)
                                        }
                                        Spacer(minLength: 0)
                                        if request.isDiscarded {
                                            KindTag("버려짐")
                                        } else if request.state == .draft {
                                            KindTag("승인 대기")
                                        }
                                    }
                                    HStack(spacing: AgentFlowSpace.u2) {
                                        QaVerdictBadge(status: request.overallVerdict)
                                        Text(request.suiteId)
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.fg3)
                                        if let participants = request.participants, !participants.isEmpty {
                                            KindTag("참여 \(participants.count)")
                                        }
                                        Spacer(minLength: 0)
                                    }
                                    if showingResults {
                                        ForEach(request.reportedResults) { attempt in
                                            HStack {
                                                Text(attempt.platform.displayName)
                                                    .font(AgentFlowFont.ui)
                                                    .foregroundStyle(palette.fg)
                                                Spacer(minLength: 0)
                                                QaVerdictBadge(status: attempt.effectiveStatus)
                                            }
                                        }
                                    }
                                }
                            }
                            .buttonStyle(TactileCardButtonStyle())

                            if state.canDiscard(request) {
                                Button("초안 버리기") {
                                    qa.send(.discard(request))
                                }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .disabled(state.isSubmitting)
                                .accessibilityIdentifier("qa-discard-\(request.requestId)")
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }

                if !showingResults {
                    InlineNotice(
                        tone: .idle,
                        icon: "desktopcomputer",
                        title: "여기서 새 요청을 만들지 않습니다",
                        detail: "커밋과 suite를 고르는 일은 데스크톱에서 합니다. 폰은 승인하고 결과를 봅니다."
                    )
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable {
            qa.send(.load(projectId: nil, afRun: nil))
            qa.send(.loadNodes)
        }
        .screenBackground(palette)
        .navigationTitle("모바일 QA")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
        .sheet(
            item: $approvalSheetRequest,
            onDismiss: {
                if let sheetId = lastApprovalSheetId {
                    NaraSheetSlotHelper.release(id: sheetId, coordinator: sheetCoordinator)
                }
                lastApprovalSheetId = nil
            }
        ) { request in
            QaApprovalSheetView(
                request: request,
                qa: qa,
                onApprovedOpenDetail: { approved in
                    NaraSheetSlotHelper.release(id: "qa-approval-\(request.requestId)", coordinator: sheetCoordinator)
                    approvalSheetRequest = nil
                    onOpenRequest(approved)
                },
                onClose: {
                    NaraSheetSlotHelper.release(id: "qa-approval-\(request.requestId)", coordinator: sheetCoordinator)
                    approvalSheetRequest = nil
                }
            )
            .presentationCornerRadius(AgentFlowRadius.xl2)
            .onAppear { lastApprovalSheetId = "qa-approval-\(request.requestId)" }
        }
        .onDisappear {
            if let sheetId = lastApprovalSheetId {
                NaraSheetSlotHelper.release(id: sheetId, coordinator: sheetCoordinator)
                lastApprovalSheetId = nil
            }
        }
        .onAppear {
            qa.send(.load(projectId: nil, afRun: nil))
            qa.send(.loadNodes)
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

        NaraSheet(title: "모바일 QA 승인", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = state.errorMessage {
                    NaraNote(
                        message: "승인이 거절되었습니다",
                        reason: error,
                        tone: .failed,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { qa.send(.clearError) }
                    )
                }

                AuthoritySummaryCard(
                    summary: AuthoritySummary(
                        title: "모바일 QA 승인",
                        runId: latest.afRun,
                        sha256: latest.shortPayloadSha,
                        facts: latest.approvalFacts().map { AuthorityFact(label: $0.label, value: $0.value) }
                    )
                )

                if let botNote = latest.botNote, !botNote.isEmpty {
                    BotProseCard(
                        agentName: latest.requestedByBotId ?? "봇",
                        text: botNote
                    )
                }

                if state.canApprove(latest) {
                    VStack(spacing: AgentFlowSpace.u2) {
                        Button(state.isSubmitting ? "승인 요청 중…" : "승인하고 실행") {
                            qa.send(.approve(latest))
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(state.isSubmitting)
                        .accessibilityIdentifier("qa-approve-button")

                        if state.canDiscard(latest) {
                            Button("초안 버리기") {
                                qa.send(.discard(latest))
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(state.isSubmitting)
                            .accessibilityIdentifier("qa-sheet-discard-button")
                        }

                        Button("닫기", action: onClose)
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                    }
                    Text("생체 인증은 붙지 않습니다. 가상 기기에서 테스트를 돌리는 일이라 결제·삭제·자격 증명이 걸리지 않습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                } else if !state.canMutate {
                    InlineNotice(
                        tone: .idle,
                        icon: "eye",
                        title: "보기 전용 프로필에서는 승인할 수 없습니다",
                        detail: "보기 전용으로 연결한 기기에서는 승인·버리기·취소·다시 실행 버튼이 보이지 않으며 서버도 요청을 거절합니다."
                    )
                } else if latest.isDiscarded {
                    NaraNote(
                        message: "버려진 초안입니다",
                        reason: "이 초안은 닫혀서 더 이상 승인하거나 실행할 수 없습니다.",
                        tone: .neutral
                    )
                } else if latest.state != .draft {
                    Button("결과 보기") {
                        onApprovedOpenDetail(latest)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                }

                InlineNotice(
                    tone: .idle,
                    icon: "shield.lefthalf.filled",
                    title: "통과해도 머지·완료는 승인되지 않습니다",
                    detail: "모바일 QA 결과는 참고 검증이며 실제 작업 완료나 머지를 자동 승인하지 않습니다."
                )
            }
            .onChange(of: latest.state) { _, newState in
                if newState == .approved {
                    onApprovedOpenDetail(latest)
                } else if latest.isDiscarded {
                    onClose()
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
    @State private var zoomedArtifact: ZoomedArtifact?

    private struct ZoomedArtifact: Identifiable {
        let id: String
        let platform: QaPlatform
        let attempt: Int
        let artifactsById: [String: QaArtifact]
        let items: [MediaLightboxItem]
        let initialIndex: Int
        let preloadedImages: [String: Image]
    }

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
                    if !state.nodeOnline || request.nodeOnline == false {
                        QaNodeOfflineBanner()
                    }

                    Text("\(request.afRun) · \(request.shortCommitSha) · \(request.suiteId) \(request.suiteVersion)")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg4)

                    if let participants = request.participants, !participants.isEmpty {
                        Text("참여 봇 · \(participants.joined(separator: ", "))")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }

                    overallCard(request, palette: palette)

                    ForEach(request.requiredPlatforms, id: \.self) { platform in
                        platformCard(request: request, platform: platform, state: state, palette: palette)
                    }

                    realDeviceManualSection(request: request, palette: palette)

                    InlineNotice(
                        tone: .idle,
                        icon: "shield.lefthalf.filled",
                        title: "통과해도 머지·완료는 승인되지 않습니다",
                        detail: "모바일 QA 결과는 참고 검증이며 실제 작업 완료나 머지를 자동 승인하지 않습니다."
                    )

                    InlineNotice(
                        tone: .idle,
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
        .overlay {
            if let zoomedArtifact {
                MediaLightbox(
                    items: zoomedArtifact.items,
                    initialIndex: zoomedArtifact.initialIndex,
                    preloadedImages: zoomedArtifact.preloadedImages,
                    loadData: { item in
                        guard let artifact = zoomedArtifact.artifactsById[item.id] else {
                            throw DomainError.invalidInput("증거 항목을 찾지 못했어요")
                        }
                        return try await loadArtifact(requestId, zoomedArtifact.platform, zoomedArtifact.attempt, artifact)
                    },
                    allowExport: false,
                    onDismiss: { self.zoomedArtifact = nil }
                )
            }
        }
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
            VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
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
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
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
            .padding(.vertical, AgentFlowLegacySpace.v13)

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

                    if let blocked = displayed.blockedReasonDescription {
                        NaraNote(message: blocked.titleKo, reason: blocked.descriptionKo, tone: .failed)
                    }

                    if let chain = displayed.resolvedBindingChain(approvedCommitSha: request.commitSha) {
                        QaBindingChainRowView(
                            chain: chain,
                            reasonCode: displayed.effectiveReasonCode
                        )
                    }

                    if let result = displayed.result {
                        KeyValueCard(rows: resultRows(result, reasonCode: displayed.effectiveReasonCode))
                    }

                    let isolatedArtifacts = request.artifacts(for: platform, attempt: displayed.attempt)
                    if !isolatedArtifacts.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            Text("증거 — attempt \(displayed.attempt)")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: AgentFlowLegacySpace.v9) {
                                    ForEach(isolatedArtifacts) { artifact in
                                        QaArtifactCardView(
                                            requestId: request.requestId,
                                            platform: platform,
                                            attempt: displayed.attempt,
                                            artifact: artifact,
                                            isFailureFrame: displayed.effectiveStatus == .fail,
                                            loadArtifact: loadArtifact,
                                            onTapImage: { image in
                                                let imageArtifacts = isolatedArtifacts.filter(\.isImage)
                                                var byId: [String: QaArtifact] = [:]
                                                let lightboxItems = imageArtifacts.map { item -> MediaLightboxItem in
                                                    let itemId = "\(platform.rawValue)-\(displayed.attempt)-\(item.artifactId)"
                                                    byId[itemId] = item
                                                    return MediaLightboxItem(
                                                        id: itemId,
                                                        filename: item.artifactId,
                                                        caption: "\(platform.displayName) · attempt \(displayed.attempt) · \(item.shaPrefix)"
                                                    )
                                                }
                                                let tappedId = "\(platform.rawValue)-\(displayed.attempt)-\(artifact.artifactId)"
                                                let startIndex = lightboxItems.firstIndex(where: { $0.id == tappedId }) ?? 0
                                                zoomedArtifact = ZoomedArtifact(
                                                    id: tappedId,
                                                    platform: platform,
                                                    attempt: displayed.attempt,
                                                    artifactsById: byId,
                                                    items: lightboxItems,
                                                    initialIndex: startIndex,
                                                    preloadedImages: [tappedId: image]
                                                )
                                            }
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
                            .buttonStyle(SurfaceSecondaryButtonStyle())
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
            .padding(.vertical, AgentFlowLegacySpace.v13)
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

    private func resultRows(_ result: QaJobResult, reasonCode: String? = nil) -> [(String, String)] {
        let passCount = result.tests.filter { $0.status == .pass }.count
        let bindingText: String
        if result.isBinaryBindingMatched {
            bindingText = "\(result.artifactSha256.map { String($0.prefix(12)) } ?? "") = 일치함"
        } else if let art = result.artifactSha256, let inst = result.installedSha256 {
            bindingText = "\(String(art.prefix(12))) ≠ \(String(inst.prefix(12)))"
        } else {
            bindingText = "대조 안 됨"
        }
        var rows: [(String, String)] = [
            ("필수 테스트", "\(passCount) / \(result.requiredTestIds.count)"),
            ("빌드 커밋", String(result.builtCommitSha.prefix(7))),
            ("산출물 · 설치본", bindingText)
        ]
        if let step = result.failedStep, !step.isEmpty {
            rows.append(("막힌 단계", step))
        }
        if let code = reasonCode ?? result.code, !code.isEmpty {
            let label = QaBlockedReason.describe(code: code)?.titleKo ?? code
            rows.append(("사유 코드", "\(label) (\(code))"))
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
                            .font(.system(size: AgentFlowTypeSize.xxs, weight: .semibold))
                            .foregroundStyle(palette.needs)
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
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

/// Dashed notice shown when the Mac QA node is offline.
public struct QaNodeOfflineBanner: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Image(systemName: "wifi.slash")
                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                .foregroundStyle(palette.fg3)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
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
}

/// 6-link binary binding chain row (`1 승인 → 2 체크아웃 → 3 빌드 → 4 설치 → 5 실행 → 6 대조`).
public struct QaBindingChainRowView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let chain: QaBindingChain
    private let reasonCode: String?

    public init(chain: QaBindingChain, reasonCode: String? = nil) {
        self.chain = chain
        self.reasonCode = reasonCode
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let links = chain.links(reasonCode: reasonCode)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let isBindingMismatch = !chain.matched
            && (reasonCode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == QaBlockedReason.bindingMismatch.rawValue
                || links.contains { $0.status == .mismatched && $0.index <= 4 })
        let headerTitle = chain.matched
            ? "결속 사슬 여섯 고리 · 모두 일치"
            : (isBindingMismatch ? "결속 사슬 여섯 고리 · 불일치" : "결속 사슬 여섯 고리 · 대조 안 됨")
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: chain.matched ? "link.badge.plus" : "exclamationmark.triangle")
                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                    .foregroundStyle(chain.matched ? palette.done : palette.failed)
                Text(headerTitle)
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(chain.matched ? palette.fg2 : palette.failed)
                Spacer(minLength: 0)
            }
            NaraFlow(
                steps: links.map { link in
                    NaraFlowStep(
                        id: String(link.index),
                        title: "\(link.index) \(link.titleKo)",
                        owner: link.displayValue,
                        state: flowStepState(for: link.status)
                    )
                }
            )
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s2))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }

    private func flowStepState(for status: QaBindingChain.LinkStatus) -> NaraFlowStepState {
        switch status {
        case .matched: return .done
        case .mismatched: return .failed
        case .missing: return .pending
        }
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
    let onTapImage: (Image) -> Void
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
        let frameStroke = palette.line2
        let thumbWidth = AgentFlowComponentSize.controlLg * 2
        let thumbHeight = AgentFlowComponentSize.controlLg * 3.5
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Group {
                switch phase {
                case .loading:
                    ProgressView().frame(width: thumbWidth, height: thumbHeight)
                case .image(let image):
                    Button {
                        onTapImage(image)
                    } label: {
                        image
                            .resizable()
                            .scaledToFit()
                            .frame(width: thumbWidth, height: thumbHeight)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(artifact.artifactId) 크게 보기")
                case .textPreview(let summary):
                    Text(summary)
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(7)
                        .padding(AgentFlowSpace.u1_5)
                        .frame(width: thumbWidth, height: thumbHeight, alignment: .topLeading)
                case .failed(let message):
                    VStack(spacing: AgentFlowSpace.u1) {
                        Image(systemName: "exclamationmark.triangle").foregroundStyle(palette.failed)
                        Text(message)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .multilineTextAlignment(.center)
                    }
                    .padding(AgentFlowSpace.u1_5)
                    .frame(width: thumbWidth, height: thumbHeight)
                }
            }
            .background(frameShape.fill(palette.sunk))
            .clipShape(frameShape)
            .overlay(frameShape.strokeBorder(frameStroke, lineWidth: AgentFlowBorder.hairline))

            HStack(spacing: AgentFlowSpace.u1) {
                if isFailureFrame {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                        .foregroundStyle(palette.failed)
                        .accessibilityLabel("실패")
                }
                Text(artifact.artifactId)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
            }
            .frame(maxWidth: thumbWidth, alignment: .leading)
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
                    let preview = UnicodeSafeText.decodeUTF8Preview(data, maxBytes: 240) ?? "\(data.count) bytes"
                    phase = .textPreview(preview)
                }
            } catch {
                phase = .failed(UserFacingCopy.errorMessageKo(error))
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

/// QA runner node summary card showing registered nodes and discovered simulators/devices (`O7`).
public struct QaNodesSummaryCard: View {
    @Environment(\.colorScheme) private var colorScheme
    private let nodes: [QaNodeSummary]

    public init(nodes: [QaNodeSummary]) {
        self.nodes = nodes
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            ForEach(nodes) { node in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Circle()
                            .fill(node.online ? palette.done : palette.fg4)
                            .frame(width: 7, height: 7)
                        Text(node.label)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Text(node.online ? "연결됨" : "오프라인")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.badgeTextColor(for: node.online ? .done : .idle, isDark: isDark))
                    }
                    if !node.simulators.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            ForEach(node.simulators) { sim in
                                HStack(spacing: AgentFlowSpace.u1_5) {
                                    KindTag(sim.platformDisplayName)
                                    Text(sim.name)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg2)
                                        .lineLimit(1)
                                    if !sim.udidOrAvd.isEmpty {
                                        Text(UnicodeSafeText.truncateCharacters(sim.udidOrAvd, maxCharacters: 12, suffix: "…"))
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.fg4)
                                            .lineLimit(1)
                                    }
                                    Spacer(minLength: 0)
                                    Text(sim.stateLabelKo)
                                        .font(AgentFlowFont.xxxs.weight(.semibold))
                                        .foregroundStyle(palette.badgeTextColor(for: sim.isReadyOrBooted ? .done : .idle, isDark: isDark))
                                }
                            }
                        }
                    } else {
                        Text("발견된 시뮬레이터 없음")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg4)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
        }
        .accessibilityIdentifier("qa-nodes-summary-card")
    }
}
