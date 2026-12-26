import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if os(iOS) && canImport(ContactsUI)
import Contacts
import ContactsUI
#endif

#if os(iOS) && canImport(ContactsUI)
struct PersonalSystemContactPicker: UIViewControllerRepresentable {
    let allowedFields: [PersonalContactField]
    let onOutcome: (PersonalContactPickerOutcome) -> Void

    final class Coordinator: NSObject, CNContactPickerDelegate {
        let allowedFields: [PersonalContactField]
        let onOutcome: (PersonalContactPickerOutcome) -> Void
        private var finished = false

        init(allowedFields: [PersonalContactField], onOutcome: @escaping (PersonalContactPickerOutcome) -> Void) {
            self.allowedFields = allowedFields
            self.onOutcome = onOutcome
        }

        func contactPicker(_ picker: CNContactPickerViewController, didSelect contact: CNContact) {
            guard !finished else { return }
            finished = true
            let outcome = PersonalContactSanitizer.extractAllowedFields(
                from: contact,
                allowedFields: allowedFields
            )
            onOutcome(outcome)
        }

        func contactPickerDidCancel(_ picker: CNContactPickerViewController) {
            guard !finished else { return }
            finished = true
            onOutcome(.cancelled)
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(allowedFields: allowedFields, onOutcome: onOutcome)
    }

    func makeUIViewController(context: Context) -> CNContactPickerViewController {
        let picker = CNContactPickerViewController()
        picker.delegate = context.coordinator
        var displayedKeys: [String] = []
        for field in allowedFields {
            switch field {
            case .displayName:
                displayedKeys.append(CNContactGivenNameKey)
                displayedKeys.append(CNContactFamilyNameKey)
            case .phone:
                displayedKeys.append(CNContactPhoneNumbersKey)
            case .email:
                displayedKeys.append(CNContactEmailAddressesKey)
            case .organization:
                displayedKeys.append(CNContactOrganizationNameKey)
            }
        }
        picker.displayedPropertyKeys = displayedKeys
        return picker
    }

    func updateUIViewController(_ uiViewController: CNContactPickerViewController, context: Context) {}
}
#endif

public struct PersonalDeviceHubView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    private let store: PersonalDeviceStore
    @State private var rejectionReason = ""
    @State private var providerResultId = ""

    public init(store: PersonalDeviceStore) {
        self.store = store
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                if let error = store.errorBanner {
                    InlineNotice(
                        tone: .failed,
                        icon: "exclamationmark.triangle",
                        title: "확인 필요",
                        detail: error
                    )
                }
                if let notice = store.statusBanner {
                    InlineNotice(
                        tone: .done,
                        icon: "checkmark.circle",
                        title: "상태 업데이트",
                        detail: notice
                    )
                }

                PersonalDeviceHeaderSectionView(
                    slice: store.headerSlice,
                    onRefresh: { Task { await store.refreshOverview() } },
                    onTogglePresence: { next in Task { await store.setPresenceOnline(next) } }
                )
                .equatable()

                PersonalConnectionsSectionView(slice: store.connectionsSlice)
                    .equatable()

                PersonalQueriesSectionView(
                    slice: store.queriesSlice,
                    onRequestCalendarAccess: { Task { await store.requestCalendarAccess() } },
                    onToggleCalendar: { id in store.toggleCalendarSelection(id) },
                    onPrepareCalendar: { request in store.prepareCalendarConsent(for: request) },
                    onSelectContact: { request in store.beginContactSelection(for: request) },
                    onDenyQuery: { request in Task { await store.denyPendingQuery(request) } }
                )
                .equatable()

                PersonalActionsSectionView(
                    slice: store.actionsSlice,
                    onReviewAction: { action in
                        rejectionReason = ""
                        providerResultId = ""
                        Task { await store.openActionReview(action) }
                    }
                )
                .equatable()

                if store.capabilities.schemaVerified && store.capabilities.webHandoff == .available {
                    PersonalWebHandoffSectionView(
                        slice: store.webHandoffSlice,
                        onRefreshStatus: { Task { await store.refreshWebHandoffStatus() } }
                    )
                    .equatable()
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("개인 비서 기기·외부 작업")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .onChange(of: scenePhase) { _, next in
            let mapped: PersonalScenePhase
            switch next {
            case .active: mapped = .active
            case .inactive: mapped = .inactive
            case .background: mapped = .background
            @unknown default: mapped = .background
            }
            store.observeScenePhase(mapped)
        }
        .task(id: store.isReceivingQueries) { await store.followPendingQueries() }
        .task(id: store.pendingQueries.isEmpty) { await store.expirePendingQueries() }
        .sheet(
            item: Binding(
                get: { store.activeConsentPreview },
                set: { if $0 == nil { store.cancelConsentPreview() } }
            )
        ) { preview in
            PersonalConsentPreviewSheet(
                preview: preview,
                isSubmitting: store.isSubmittingQuery,
                onConfirm: { Task { await store.confirmConsentAndSend() } },
                onDeny: { Task { await store.denyPendingQuery(preview.request) } },
                onCancel: { store.cancelConsentPreview() }
            )
        }
        .sheet(
            item: Binding(
                get: { store.reviewingAction },
                set: { if $0 == nil { store.closeActionReview() } }
            )
        ) { action in
            let latest = store.actions.first(where: { $0.actionId == action.actionId }) ?? action
            PersonalActionReviewSheet(
                action: latest,
                canApprove: store.canPerformMutations,
                canExecute: store.canExecuteAction(latest),
                canReconcile: store.canReconcileAction(latest),
                isLoadingDetail: store.isLoadingActionDetail,
                isLoadingAudit: store.isLoadingAudit,
                auditEntries: store.actionAuditById[latest.actionId],
                isBusy: store.busyActionId == latest.actionId,
                rejectionReason: $rejectionReason,
                providerResultId: $providerResultId,
                onApprove: {
                    Task {
                        await store.confirmActionApproval(latest)
                    }
                },
                onExecute: {
                    Task {
                        await store.executeAction(latest)
                    }
                },
                onReconcile: {
                    let resultId = providerResultId
                    Task {
                        await store.reconcileAction(latest, providerResultId: resultId)
                    }
                },
                onLoadAudit: {
                    Task {
                        await store.loadActionAudit(latest.actionId)
                    }
                },
                onReject: {
                    let reason = rejectionReason
                    Task {
                        await store.rejectAction(latest, reason: reason)
                    }
                },
                onClose: { store.closeActionReview() }
            )
        }
        #if os(iOS) && canImport(ContactsUI)
        .sheet(
            item: Binding(
                get: { store.activeContactPickerRequest },
                set: { if $0 == nil, let req = store.activeContactPickerRequest {
                    store.completeContactSelection(for: req, outcome: .cancelled)
                } }
            )
        ) { request in
            if case .contactSelected(let scope) = request.scope {
                PersonalSystemContactPicker(allowedFields: scope.allowedFields) { outcome in
                    store.completeContactSelection(for: request, outcome: outcome)
                }
            }
        }
        #endif
    }
}

private struct PersonalDeviceHeaderSectionView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    let slice: PersonalDeviceHeaderSlice
    let onRefresh: () -> Void
    let onTogglePresence: (Bool) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "기기 권한과 연결 범위")
            if slice.isReadOnly {
                InlineNotice(
                    tone: .needs,
                    icon: "lock.shield",
                    title: "보기 전용 기기 (조작 차단)",
                    detail: "이 기기는 보기 전용으로 연결되어 있어 자료 공유와 외부 작업 승인이 모두 차단됩니다."
                )
            } else if !slice.isStandardVerified {
                InlineNotice(
                    tone: .failed,
                    icon: "exclamationmark.shield",
                    title: "권한 미확인 (조작 차단)",
                    detail: "표준 기기 권한이 확인되지 않아 자료 공유와 승인을 수행할 수 없습니다."
                )
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ViewThatFits(in: .horizontal) {
                    HStack {
                        Text("기기 권한")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: AgentFlowSpace.u2)
                        Text(slice.scope?.permissionSummaryKo ?? "미확인")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("기기 권한")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text(slice.scope?.permissionSummaryKo ?? "미확인")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
                .fixedSize(horizontal: false, vertical: true)

                ViewThatFits(in: .horizontal) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        refreshButton
                        if slice.isStandardVerified {
                            presenceButton
                        }
                    }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        refreshButton
                        if slice.isStandardVerified {
                            presenceButton
                        }
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        }
    }

    private var refreshButton: some View {
        Button(slice.isLoading ? "불러오는 중..." : "상태 새로고침", action: onRefresh)
            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            .disabled(slice.isLoading)
            .frame(minHeight: 44)
            .accessibilityIdentifier("personal-device-refresh")
    }

    private var presenceButton: some View {
        Button(slice.isPresenceOnline ? "기기 조회 수신 끄기" : "기기 조회 수신 켜기") {
            onTogglePresence(!slice.isPresenceOnline)
        }
        .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
        .frame(minHeight: 44)
        .accessibilityIdentifier("personal-device-presence-toggle")
    }
}

private struct PersonalConnectionsSectionView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    let slice: PersonalDeviceConnectionsSlice

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "연결별 읽기·승인 상태")
            if slice.connections.isEmpty {
                EmptyStateCard(
                    title: "연결된 외부 계정이 없습니다",
                    detail: "소유자 데스크톱에서 계정을 연결하면 읽기 및 승인 가능 상태가 표시됩니다."
                )
            } else {
                VStack(spacing: 0) {
                    ForEach(slice.connections) { item in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text(item.label)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                                .fixedSize(horizontal: false, vertical: true)
                            Text("\(item.serviceKind) · \(item.readStatusLabelKo) · \(item.approvalStatusLabelKo)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(AgentFlowSpace.u3)
                        if item.id != slice.connections.last?.id {
                            Divider()
                        }
                    }
                }
                .agentFlowCard()
            }
        }
    }
}

private struct PersonalQueriesSectionView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    let slice: PersonalDeviceQueriesSlice
    let onRequestCalendarAccess: () -> Void
    let onToggleCalendar: (String) -> Void
    let onPrepareCalendar: (PersonalDevicePendingRequest) -> Void
    let onSelectContact: (PersonalDevicePendingRequest) -> Void
    let onDenyQuery: (PersonalDevicePendingRequest) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "기기 일정·선택 연락처 조회")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text("캘린더 권한: \(slice.calendarAuth.localizedLabelKo)")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                Text(slice.calendarAuth.guidanceKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                if slice.calendarAuth == .notDetermined {
                    Button("캘린더 권한 확인", action: onRequestCalendarAccess)
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("personal-calendar-request-auth")
                }
                if slice.calendarAuth.canReadBusyIntervals && !slice.calendars.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("조회 허용 캘린더")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        ForEach(slice.calendars) { calendar in
                            let selected = slice.selectedCalendarIds.contains(calendar.id)
                            Button {
                                onToggleCalendar(calendar.id)
                            } label: {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    Image(systemName: selected ? "checkmark.square.fill" : "square")
                                    Text(calendar.title)
                                        .fixedSize(horizontal: false, vertical: true)
                                    Spacer(minLength: 0)
                                }
                                .frame(minHeight: 44)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()

            ForEach(slice.endedQueries) { request in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text(request.queryKind.localizedLabelKo)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                    Text("시간이 지났거나 취소된 질문이라 답할 수 없어요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("personal-query-ended-\(request.requestId)")
            }

            if slice.pendingQueries.isEmpty && slice.endedQueries.isEmpty {
                EmptyStateCard(
                    title: "대기 중인 기기 조회 요청이 없습니다",
                    detail: "요청이 도착하면 대상 봇과 공유 필드를 미리 확인한 뒤 최소 범위만 전달합니다."
                )
            } else {
                ForEach(slice.pendingQueries) { request in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text(request.queryKind.localizedLabelKo)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        Text("대상 봇: \(request.botId) · 만료: \(UserFacingCopy.formatIsoDateTimeKo(request.expiresAtISO))")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                        switch request.scope {
                        case .calendarBusy(let scope):
                            Text("기간: \(UserFacingCopy.formatIsoDateTimeKo(scope.startISO)) ~ \(UserFacingCopy.formatIsoDateTimeKo(scope.endISO)) (\(scope.timeZone))")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                        case .contactSelected(let scope):
                            let fields = scope.allowedFields.map(\.localizedLabelKo).joined(separator: ", ")
                            Text("요청 필드: \(fields) (선택한 1명만 전달)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        if slice.canShareData {
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    primaryQueryButton(request)
                                    denyQueryButton(request)
                                }
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                                    primaryQueryButton(request)
                                    denyQueryButton(request)
                                }
                            }
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }
            }
        }
    }

    @ViewBuilder
    private func primaryQueryButton(_ request: PersonalDevicePendingRequest) -> some View {
        switch request.queryKind {
        case .calendarBusy:
            Button("공유 범위 미리보기") {
                onPrepareCalendar(request)
            }
            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
            .disabled(slice.isSubmitting || !slice.calendarAuth.canReadBusyIntervals)
            .frame(minHeight: 44)
        case .contactSelected:
            Button("연락처 1명 선택") {
                onSelectContact(request)
            }
            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
            .disabled(slice.isSubmitting)
            .frame(minHeight: 44)
        }
    }

    private func denyQueryButton(_ request: PersonalDevicePendingRequest) -> some View {
        Button("거절") {
            onDenyQuery(request)
        }
        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
        .disabled(slice.isSubmitting)
        .frame(minHeight: 44)
        .accessibilityIdentifier("personal-query-deny-\(request.requestId)")
    }
}

private struct PersonalActionsSectionView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    let slice: PersonalActionsSlice
    let onReviewAction: (PersonalActionRecord) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "외부 작업 승인 확인")
            if slice.actions.isEmpty {
                EmptyStateCard(
                    title: "확인할 외부 작업이 없습니다",
                    detail: "메일 발송·메신저 전송·일정 생성 승인 요청이 도착하면 이 목록에 표시됩니다."
                )
            } else {
                ForEach(slice.actions) { action in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        ViewThatFits(in: .horizontal) {
                            HStack {
                                Text(action.actionKind?.localizedLabelKo ?? action.rawActionKind)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: AgentFlowSpace.u2)
                                Text(action.state.localizedLabelKo)
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg2)
                            }
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                Text(action.actionKind?.localizedLabelKo ?? action.rawActionKind)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Text(action.state.localizedLabelKo)
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg2)
                            }
                        }
                        .fixedSize(horizontal: false, vertical: true)

                        Text("계정: \(action.accountId) · 대상: \(action.targetRef)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)

                        if action.state.isTerminalOrResolved {
                            let resolvedDetail = [
                                action.outcomeCode.map { "결과: \($0)" },
                                action.approvedDevice.map { "처리기기: \($0)" },
                                action.externalRef.map { "참조: \($0)" }
                            ].compactMap { $0 }.joined(separator: " · ")
                            if !resolvedDetail.isEmpty {
                                Text(resolvedDetail)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }

                        if slice.canApprove && action.state.isActionable {
                            let label = action.approvedAtMs != nil ? "실행 확인" : "내용 확인 및 승인"
                            Button(label) {
                                onReviewAction(action)
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                            .disabled(slice.busyActionId == action.actionId)
                            .frame(minHeight: 44)
                            .accessibilityIdentifier("personal-action-review-\(action.actionId)")
                        } else if slice.canExecute && action.needsReconcile {
                            Button("실행 결과 확인") {
                                onReviewAction(action)
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                            .disabled(slice.busyActionId == action.actionId)
                            .frame(minHeight: 44)
                            .accessibilityIdentifier("personal-action-reconcile-\(action.actionId)")
                        } else if slice.canExecute {
                            Button("변경 기록 보기") {
                                onReviewAction(action)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                            .frame(minHeight: 44)
                            .accessibilityIdentifier("personal-action-audit-\(action.actionId)")
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
                }
            }
        }
    }
}

private struct PersonalWebHandoffSectionView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    let slice: PersonalWebHandoffSlice
    let onRefreshStatus: () -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "웹 로그인 인계 상태")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text(slice.status.state.localizedLabelKo)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                Text(slice.status.guidanceKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                if let siteId = slice.status.siteId, let origin = slice.status.origin {
                    Text("사이트: \(siteId) (\(origin))")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button(slice.isRefreshing ? "서버 상태 확인 중..." : "서버 인계 상태 다시 확인", action: onRefreshStatus)
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .disabled(slice.isRefreshing)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("personal-web-handoff-refresh")
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        }
    }
}

public struct PersonalConsentPreviewSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let preview: PersonalConsentPreview
    let isSubmitting: Bool
    let onConfirm: () -> Void
    let onDeny: () -> Void
    let onCancel: () -> Void

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    InlineNotice(
                        tone: .needs,
                        icon: "hand.raised",
                        title: "공유 전 최종 확인",
                        detail: "승인한 최소 범위만 1회 전달됩니다. 일정 제목·메모·장소와 선택하지 않은 연락처는 절대 전송되지 않습니다."
                    )
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("대상 봇: \(preview.request.botId)")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text("요청 종류: \(preview.request.queryKind.localizedLabelKo)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                        if let window = preview.windowDescription {
                            Text("조회 기간: \(window)")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                        }
                        if let count = preview.busyIntervalCount {
                            Text("전달할 바쁨 구간 수: \(count)개")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                        }
                        if !preview.sharedFieldLabels.isEmpty {
                            Text("전달 필드: \(preview.sharedFieldLabels.joined(separator: ", "))")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                        }
                        ForEach(preview.sharedFieldValues, id: \.self) { line in
                            Text(line)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg)
                        }
                        Text("만료 시각: \(UserFacingCopy.formatIsoDateTimeKo(preview.request.expiresAtISO))")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()

                    VStack(spacing: AgentFlowSpace.u2) {
                        Button(isSubmitting ? "전달 중..." : "최소 범위 공유 승인", action: onConfirm)
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .disabled(isSubmitting)
                        Button("요청 거절", action: onDeny)
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .disabled(isSubmitting)
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle("공유 동의 미리보기")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onCancel)
                }
            }
        }
    }
}

private struct PersonalActionReviewSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let action: PersonalActionRecord
    let canApprove: Bool
    let canExecute: Bool
    let canReconcile: Bool
    let isLoadingDetail: Bool
    let isLoadingAudit: Bool
    let auditEntries: [PersonalActionAuditEntry]?
    let isBusy: Bool
    @Binding var rejectionReason: String
    @Binding var providerResultId: String
    let onApprove: () -> Void
    let onExecute: () -> Void
    let onReconcile: () -> Void
    let onLoadAudit: () -> Void
    let onReject: () -> Void
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if !action.state.isActionable {
                        InlineNotice(
                            tone: .done,
                            icon: "checkmark.seal",
                            title: "이미 처리된 작업",
                            detail: "현재 상태: \(action.state.localizedLabelKo)"
                        )
                    } else {
                        InlineNotice(
                            tone: .needs,
                            icon: "faceid",
                            title: "생체 확인 후 서버 최신 상태 재조회",
                            detail: "승인 직전 계정과 작업 상태를 다시 확인한 뒤 1회 승인을 실행합니다."
                        )
                        if action.confirmRepeat {
                            InlineNotice(
                                tone: .failed,
                                icon: "exclamationmark.triangle",
                                title: "반복 실행 재확인 요청",
                                detail: "이전에 처리한 것과 같은 외부 작업을 다시 실행하도록 요청되었습니다. 내용을 꼼꼼히 확인하세요."
                            )
                        }
                    }

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text(action.actionKind?.localizedLabelKo ?? action.rawActionKind)
                            .font(AgentFlowFont.h2)
                            .foregroundStyle(palette.fg)
                        Text("계정: \(action.accountId)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                        Text("대상: \(action.targetRef)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                        if isLoadingDetail && action.previewSummaryLines.isEmpty {
                            ProgressView("작업 상세 미리보기를 불러오는 중...")
                        } else if action.previewSummaryLines.isEmpty {
                            Text("미리보기 내용을 불러오지 못해 승인을 차단했습니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.failed)
                        } else {
                            ForEach(action.previewSummaryLines, id: \.self) { line in
                                Text(line)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg)
                            }
                        }
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()

                    if canExecute {
                        InlineNotice(
                            tone: .needs,
                            icon: "play.circle",
                            title: "명시 실행 대기",
                            detail: "승인 직후 자동 실행되지 않습니다. 내용을 확인한 뒤 직접 실행하세요."
                        )
                        Button(isBusy ? "실행 중..." : "외부 작업 실행", action: onExecute)
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .disabled(isBusy || isLoadingDetail)
                            .accessibilityIdentifier("personal-action-execute-button")
                    } else if canReconcile {
                        InlineNotice(
                            tone: .failed,
                            icon: "questionmark.circle",
                            title: "실행 결과 불확실",
                            detail: "자동 재실행하지 말고 외부 결과 확인을 먼저 진행하세요."
                        )
                        TextField("외부 결과 ID (선택)", text: $providerResultId)
                            .textFieldStyle(.roundedBorder)
                        Button(isBusy ? "확인 중..." : "실행 결과 확인", action: onReconcile)
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .disabled(isBusy)
                            .accessibilityIdentifier("personal-action-reconcile-button")
                    } else if canApprove && action.state.isActionable && action.approvedAtMs == nil {
                        TextField("거절 사유 (선택)", text: $rejectionReason)
                            .textFieldStyle(.roundedBorder)
                        VStack(spacing: AgentFlowSpace.u2) {
                            Button(isBusy ? "확인 중..." : "생체 확인 후 승인", action: onApprove)
                                .buttonStyle(AchromaticPrimaryButtonStyle())
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .disabled(isBusy || isLoadingDetail || action.previewSummaryLines.isEmpty)
                            Button("거절", action: onReject)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .disabled(isBusy)
                        }
                    }

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Button(isLoadingAudit ? "기록 불러오는 중..." : "변경 기록 조회", action: onLoadAudit)
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .disabled(isLoadingAudit)
                            .accessibilityIdentifier("personal-action-load-audit")
                        if let auditEntries {
                            if auditEntries.isEmpty {
                                Text("기록된 변경 내역이 없습니다.")
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            } else {
                                ForEach(auditEntries) { entry in
                                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                        Text("\(entry.eventKind) · \(entry.outcome)")
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .foregroundStyle(palette.fg)
                                        Text("\(UserFacingCopy.actorLabelKo(entry.actor)) · \(entry.outcomeCode)")
                                            .font(AgentFlowFont.monoSmall)
                                            .foregroundStyle(palette.fg3)
                                    }
                                    .padding(AgentFlowSpace.u2)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .agentFlowCard()
                                }
                            }
                        }
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle("외부 작업 확인")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onClose)
                }
            }
        }
    }
}

struct SettingsPersonalDeviceGate: View {
    let connection: ConnectionStore
    let estopActive: Bool
    let clientOverride: (any PersonalDeviceClientProtocol)?
    @State private var store: PersonalDeviceStore?
    @State private var storeBoundary: PersonalDeviceBoundaryKey?

    init(
        connection: ConnectionStore,
        estopActive: Bool = false,
        clientOverride: (any PersonalDeviceClientProtocol)? = nil
    ) {
        self.connection = connection
        self.estopActive = estopActive
        self.clientOverride = clientOverride
    }

    private var currentBoundary: PersonalDeviceBoundaryKey {
        PersonalDeviceBoundaryKey(connection.state)
    }

    var body: some View {
        Group {
            if let activeStore = store {
                PersonalDeviceHubView(store: activeStore)
            } else {
                EmptyStateCard(
                    title: "연결된 Nara 호스트가 없습니다",
                    detail: "호스트와 페어링한 뒤 기기 조회 및 외부 작업 승인을 사용할 수 있습니다."
                )
            }
        }
        .onChange(of: estopActive, initial: true) { _, next in
            store?.observeEstop(next)
        }
        .task(id: currentBoundary) {
            let boundary = currentBoundary
            if let existing = store {
                existing.observeConnection(connection.state)
                existing.observeEstop(estopActive)
            }
            guard let client = clientOverride ?? connection.state.workspace?.personalDeviceClient() else {
                store = nil
                storeBoundary = nil
                return
            }
            if store == nil || storeBoundary != boundary {
                let created = PersonalDeviceStore(boundary: boundary, client: client, estopActive: estopActive)
                store = created
                storeBoundary = boundary
                await created.refreshOverview()
            } else if let existing = store {
                await existing.refreshOverview()
            }
        }
    }
}
