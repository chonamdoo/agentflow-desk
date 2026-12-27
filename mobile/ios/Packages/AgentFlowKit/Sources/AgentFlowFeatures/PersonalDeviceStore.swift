import AgentFlowData
import AgentFlowDomain
import Foundation
import Observation

public struct PersonalConsentPreview: Identifiable, Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    public let request: PersonalDevicePendingRequest
    public let payload: PersonalDeviceResponsePayload
    public let token: PersonalResponseToken
    public let windowDescription: String?
    public let sharedFieldLabels: [String]
    public let sharedFieldValues: [String]
    public let busyIntervalCount: Int?

    public var id: String { request.requestId }

    public init(
        request: PersonalDevicePendingRequest,
        payload: PersonalDeviceResponsePayload,
        token: PersonalResponseToken,
        windowDescription: String?,
        sharedFieldLabels: [String],
        sharedFieldValues: [String] = [],
        busyIntervalCount: Int?
    ) {
        self.request = request
        self.payload = payload
        self.token = token
        self.windowDescription = windowDescription
        self.sharedFieldLabels = sharedFieldLabels
        self.sharedFieldValues = sharedFieldValues
        self.busyIntervalCount = busyIntervalCount
    }

    public var description: String { "PersonalConsentPreview(requestId:\(request.requestId),kind:\(request.queryKind.rawValue))" }
    public var debugDescription: String { "PersonalConsentPreview(requestId:\(request.requestId),kind:\(request.queryKind.rawValue))" }
}

public struct PersonalDeviceHeaderSlice: Sendable, Equatable {
    public let scope: MobileScope?
    public let isStandardVerified: Bool
    public let isReadOnly: Bool
    public let isLoading: Bool
    public let isPresenceOnline: Bool
    public let deviceId: String?
    public let calendarAuth: PersonalCalendarAuthorizationState
    public let capabilities: PersonalCapabilitiesSnapshot

    public init(
        scope: MobileScope?,
        isStandardVerified: Bool,
        isReadOnly: Bool,
        isLoading: Bool,
        isPresenceOnline: Bool,
        deviceId: String?,
        calendarAuth: PersonalCalendarAuthorizationState,
        capabilities: PersonalCapabilitiesSnapshot
    ) {
        self.scope = scope
        self.isStandardVerified = isStandardVerified
        self.isReadOnly = isReadOnly
        self.isLoading = isLoading
        self.isPresenceOnline = isPresenceOnline
        self.deviceId = deviceId
        self.calendarAuth = calendarAuth
        self.capabilities = capabilities
    }
}

public struct PersonalDeviceConnectionsSlice: Sendable, Equatable {
    public let connections: [PersonalConnectionAccessSummary]

    public init(connections: [PersonalConnectionAccessSummary]) {
        self.connections = connections
    }
}

public struct PersonalDeviceQueriesSlice: Sendable, Equatable {
    public let canShareData: Bool
    public let calendarAuth: PersonalCalendarAuthorizationState
    public let calendars: [PersonalCalendarDescriptor]
    public let selectedCalendarIds: Set<String>
    public let pendingQueries: [PersonalDevicePendingRequest]
    public let endedQueries: [PersonalDevicePendingRequest]
    public let isSubmitting: Bool

    public init(
        canShareData: Bool,
        calendarAuth: PersonalCalendarAuthorizationState,
        calendars: [PersonalCalendarDescriptor],
        selectedCalendarIds: Set<String>,
        pendingQueries: [PersonalDevicePendingRequest],
        endedQueries: [PersonalDevicePendingRequest] = [],
        isSubmitting: Bool
    ) {
        self.canShareData = canShareData
        self.calendarAuth = calendarAuth
        self.calendars = calendars
        self.selectedCalendarIds = selectedCalendarIds
        self.pendingQueries = pendingQueries
        self.endedQueries = endedQueries
        self.isSubmitting = isSubmitting
    }
}

public struct PersonalActionsSlice: Sendable, Equatable {
    public let canApprove: Bool
    public let canExecute: Bool
    public let actions: [PersonalActionRecord]
    public let busyActionId: String?

    public init(
        canApprove: Bool,
        canExecute: Bool = false,
        actions: [PersonalActionRecord],
        busyActionId: String?
    ) {
        self.canApprove = canApprove
        self.canExecute = canExecute
        self.actions = actions
        self.busyActionId = busyActionId
    }
}

public struct PersonalWebHandoffSlice: Sendable, Equatable {
    public let status: PersonalWebHandoffStatus
    public let isRefreshing: Bool

    public init(status: PersonalWebHandoffStatus, isRefreshing: Bool) {
        self.status = status
        self.isRefreshing = isRefreshing
    }
}

@MainActor
@Observable
public final class PersonalDeviceStore {
    public private(set) var boundary: PersonalDeviceBoundaryKey
    public private(set) var gate = PersonalResponseGate()
    public private(set) var capabilities: PersonalCapabilitiesSnapshot = .unverified
    public private(set) var connections: [PersonalConnectionAccessSummary] = []
    public private(set) var pendingQueries: [PersonalDevicePendingRequest] = []
    public private(set) var endedQueries: [PersonalDevicePendingRequest] = []
    public private(set) var actions: [PersonalActionRecord] = []
    public private(set) var webHandoffStatus: PersonalWebHandoffStatus = .ownerHostGuidance(capability: .unverified)
    public private(set) var calendarAuth: PersonalCalendarAuthorizationState
    public private(set) var availableCalendars: [PersonalCalendarDescriptor] = []
    public private(set) var selectedCalendarIds: Set<String> = []
    public private(set) var isPresenceOnline = false
    public private(set) var deviceId: String?
    public private(set) var isLoading = false
    public private(set) var isSubmittingQuery = false
    public private(set) var isRefreshingHandoff = false
    public private(set) var isLoadingActionDetail = false
    public private(set) var isLoadingAudit = false
    public private(set) var actionAuditById: [String: [PersonalActionAuditEntry]] = [:]
    public private(set) var busyActionId: String?
    public private(set) var activeConsentPreview: PersonalConsentPreview?
    public private(set) var activeContactPickerRequest: PersonalDevicePendingRequest?
    public private(set) var reviewingAction: PersonalActionRecord?
    public private(set) var statusBanner: String?
    public private(set) var errorBanner: String?
    public private(set) var scenePhase: PersonalScenePhase = .active
    public private(set) var estopActive: Bool
    public private(set) var trackedWebSessionId: String?

    public var isSceneActive: Bool { scenePhase == .active }

    @ObservationIgnored private let client: any PersonalDeviceClientProtocol
    @ObservationIgnored private let calendarProvider: any PersonalCalendarBusyProviding
    @ObservationIgnored private let biometrics: any BiometricAuthenticator
    @ObservationIgnored private let now: @Sendable () -> Date
    @ObservationIgnored private var activeCancels: [UUID: @Sendable () -> Void] = [:]
    @ObservationIgnored private var isBiometricPromptActive = false
    @ObservationIgnored private var overviewSeq: UInt64 = 0
    @ObservationIgnored private var activeOverviewCount = 0
    @ObservationIgnored private var presenceSeq: UInt64 = 0
    @ObservationIgnored private var presenceSentAt: Date?
    @ObservationIgnored private var presenceRenewal: Task<Void, Never>?
    @ObservationIgnored private var presenceChanges = 0
    @ObservationIgnored private var answeredRequestIds: Set<String> = []
    @ObservationIgnored private var handoffSeq: UInt64 = 0
    @ObservationIgnored private var actionDetailSeq: UInt64 = 0

    public init(
        boundary: PersonalDeviceBoundaryKey,
        client: any PersonalDeviceClientProtocol,
        calendarProvider: any PersonalCalendarBusyProviding = EventKitCalendarBusyProvider(),
        biometrics: any BiometricAuthenticator = LocalBiometricAuthenticator(),
        estopActive: Bool = false,
        now: @escaping @Sendable () -> Date = { Date() }
    ) {
        self.boundary = boundary
        self.client = client
        self.calendarProvider = calendarProvider
        self.biometrics = biometrics
        self.estopActive = estopActive
        self.now = now
        let initialAuth = calendarProvider.authorizationState()
        self.calendarAuth = initialAuth
        if initialAuth.canReadBusyIntervals {
            let calendars = calendarProvider.availableCalendars()
            self.availableCalendars = calendars
            self.selectedCalendarIds = Set(calendars.map(\.id))
        }
    }

    public var canPerformMutations: Bool {
        boundary.isStandardVerified && (scenePhase == .active || (scenePhase == .inactive && isBiometricPromptActive))
    }

    public func observeEstop(_ active: Bool) {
        guard estopActive != active else { return }
        estopActive = active
    }

    public func canExecuteAction(_ action: PersonalActionRecord) -> Bool {
        Wave3ParityPolicy.canExecutePersonalAction(
            scope: boundary.scope,
            capabilities: capabilities,
            action: action,
            estopActive: estopActive,
            now: now()
        ) && (scenePhase == .active || (scenePhase == .inactive && isBiometricPromptActive))
    }

    public func canReconcileAction(_ action: PersonalActionRecord) -> Bool {
        Wave3ParityPolicy.canReconcilePersonalAction(
            scope: boundary.scope,
            capabilities: capabilities,
            action: action,
            estopActive: estopActive
        ) && scenePhase == .active
    }

    public var headerSlice: PersonalDeviceHeaderSlice {
        PersonalDeviceHeaderSlice(
            scope: boundary.scope,
            isStandardVerified: boundary.isStandardVerified,
            isReadOnly: boundary.isReadOnly,
            isLoading: isLoading,
            isPresenceOnline: isPresenceOnline,
            deviceId: deviceId,
            calendarAuth: calendarAuth,
            capabilities: capabilities
        )
    }

    public var connectionsSlice: PersonalDeviceConnectionsSlice {
        PersonalDeviceConnectionsSlice(connections: connections)
    }

    public var queriesSlice: PersonalDeviceQueriesSlice {
        PersonalDeviceQueriesSlice(
            canShareData: canPerformMutations,
            calendarAuth: calendarAuth,
            calendars: availableCalendars,
            selectedCalendarIds: selectedCalendarIds,
            pendingQueries: pendingQueries,
            endedQueries: endedQueries,
            isSubmitting: isSubmittingQuery
        )
    }

    public var actionsSlice: PersonalActionsSlice {
        PersonalActionsSlice(
            canApprove: canPerformMutations,
            canExecute: !estopActive && canPerformMutations && capabilities.schemaVerified && capabilities.assistAction == .available,
            actions: actions,
            busyActionId: busyActionId
        )
    }

    public var webHandoffSlice: PersonalWebHandoffSlice {
        PersonalWebHandoffSlice(
            status: webHandoffStatus,
            isRefreshing: isRefreshingHandoff
        )
    }

    public func observeConnection(_ state: ConnectionState) {
        let next = PersonalDeviceBoundaryKey(state)
        guard next != boundary else { return }
        boundary = next
        let reason: PersonalDiscardReason = (next.profileId == nil || next.requiresRepair)
            ? .deviceDisconnected
            : .hostSwitched
        invalidateAndDiscard(reason: reason, clearLoadedState: true)
    }

    public func observeScenePhase(_ phase: PersonalScenePhase) {
        guard phase != scenePhase else { return }
        scenePhase = phase
        switch phase {
        case .background:
            invalidateAndDiscard(reason: .sceneBackgrounded, clearLoadedState: false)
        case .inactive:
            if !isBiometricPromptActive {
                activeConsentPreview = nil
                activeContactPickerRequest = nil
                gate.recordDiscard(.sceneBackgrounded)
            }
        case .active:
            refreshCalendarAuthorization()
        }
    }

    public func observeScenePhase(isActive: Bool) {
        observeScenePhase(isActive ? .active : .background)
    }

    public func handlePermissionRevoked() {
        refreshCalendarAuthorization()
        invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: false)
        errorBanner = "권한이 철회되어 진행 중인 요청과 응답을 즉시 폐기했습니다."
    }

    public func refreshCalendarAuthorization() {
        let latest = calendarProvider.authorizationState()
        let hadRead = calendarAuth.canReadBusyIntervals
        calendarAuth = latest
        if latest.canReadBusyIntervals {
            let calendars = calendarProvider.availableCalendars()
            availableCalendars = calendars
            let validIds = Set(calendars.map(\.id))
            if selectedCalendarIds.isEmpty {
                selectedCalendarIds = validIds
            } else {
                selectedCalendarIds = selectedCalendarIds.intersection(validIds)
            }
        } else {
            availableCalendars = []
            selectedCalendarIds = []
            if hadRead {
                invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: false)
                errorBanner = "캘린더 권한이 철회되어 대기 중인 공유 미리보기를 폐기했습니다."
            }
        }
    }

    public func requestCalendarAccess() async {
        let updated = await calendarProvider.requestAccess()
        calendarAuth = updated
        if updated.canReadBusyIntervals {
            let calendars = calendarProvider.availableCalendars()
            availableCalendars = calendars
            selectedCalendarIds = Set(calendars.map(\.id))
            statusBanner = "캘린더 접근 상태를 확인했습니다: \(updated.localizedLabelKo)"
        } else {
            availableCalendars = []
            selectedCalendarIds = []
            errorBanner = updated.guidanceKo
        }
    }

    public func toggleCalendarSelection(_ calendarId: String) {
        if selectedCalendarIds.contains(calendarId) {
            selectedCalendarIds.remove(calendarId)
        } else {
            selectedCalendarIds.insert(calendarId)
        }
    }

    public func refreshOverview(webSessionId: String? = nil) async {
        if let webSessionId {
            trackedWebSessionId = webSessionId
        }
        guard boundary.profileId != nil, !boundary.requiresRepair else {
            invalidateAndDiscard(reason: .deviceDisconnected, clearLoadedState: true)
            return
        }
        let token = gate.begin()
        overviewSeq &+= 1
        let mySeq = overviewSeq
        let presenceAtStart = presenceSeq
        activeOverviewCount += 1
        isLoading = true
        errorBanner = nil
        let sessionToCheck = trackedWebSessionId
        defer {
            activeOverviewCount = max(0, activeOverviewCount - 1)
            isLoading = activeOverviewCount > 0
        }
        do {
            let payload = try await runTracked { [client] in
                try await client.fetchOverview(webSessionId: sessionToCheck)
            }
            guard gate.isCurrent(token), overviewSeq == mySeq else { return }
            capabilities = payload.capabilities
            connections = payload.connections
            if presenceSeq == presenceAtStart { showOpenQueries(payload.pendingQueries) }
            actions = payload.actions
            webHandoffStatus = payload.webHandoffStatus
            if !payload.capabilities.schemaVerified || payload.capabilities.webHandoff != .available {
                handoffSeq &+= 1
                isRefreshingHandoff = false
            }
            deviceId = payload.deviceId
        } catch {
            if error is CancellationError || Task.isCancelled { return }
            guard gate.isCurrent(token), overviewSeq == mySeq else { return }
            handleNetworkError(error)
        }
    }

    public func setPresenceOnline(_ online: Bool, ttlSecs: UInt64 = 60) async {
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 기기 조회 상태를 변경할 수 없습니다."
            return
        }
        presenceChanges += 1
        defer { presenceChanges -= 1 }
        await presenceRenewal?.value
        guard canPerformMutations else { return }
        let token = gate.begin()
        presenceSeq &+= 1
        let mySeq = presenceSeq
        errorBanner = nil
        let supported = supportedQueryKinds
        do {
            let state = try await runTracked { [client] in
                try await client.updatePresence(
                    online: online,
                    supportedKinds: supported,
                    ttlSecs: ttlSecs
                )
            }
            guard gate.isCurrent(token), presenceSeq == mySeq else { return }
            deviceId = state.deviceId
            presenceSentAt = now()
            isPresenceOnline = state.online
            if !state.online {
                presenceSeq &+= 1
                showOpenQueries([])
            }
            statusBanner = state.online ? "이 기기에서 조회 요청을 받을 수 있습니다." : "기기 조회 수신을 중지했습니다."
        } catch {
            guard gate.isCurrent(token), presenceSeq == mySeq else { return }
            handleNetworkError(error)
        }
    }

    private var supportedQueryKinds: [PersonalQueryKind] {
        calendarAuth.canReadBusyIntervals ? [.calendarBusy, .contactSelected] : [.contactSelected]
    }

    public var isReceivingQueries: Bool { isPresenceOnline && canPerformMutations }

    public func followPendingQueries(
        pause: @Sendable () async throws -> Void = { try await Task.sleep(for: .seconds(3)) }
    ) async {
        while !Task.isCancelled, isPresenceOnline, boundary.isStandardVerified, scenePhase != .background {
            if isReceivingQueries, presenceSentAt.map({ now().timeIntervalSince($0) >= 30 }) ?? true, presenceChanges == 0 {
                await renewPresenceOnce()
            }
            guard !Task.isCancelled, isPresenceOnline else { return }
            if isReceivingQueries { await readPendingQueries() }
            do { try await pause() } catch { return }
        }
    }

    func expirePendingQueries() async {
        while !Task.isCancelled, !pendingQueries.isEmpty {
            if !isSubmittingQuery { showOpenQueries(pendingQueries) }
            do { try await Task.sleep(for: .seconds(3)) } catch { return }
        }
    }

    private func renewPresenceOnce() async {
        if let running = presenceRenewal {
            await running.value
            return
        }
        let renewal = Task {
            await self.renewPresence()
            self.presenceRenewal = nil
        }
        presenceRenewal = renewal
        await renewal.value
    }

    private func renewPresence() async {
        let token = gate.begin()
        let mySeq = presenceSeq
        let supported = supportedQueryKinds
        do {
            let state = try await runTracked { [client] in
                try await client.updatePresence(online: true, supportedKinds: supported, ttlSecs: 60)
            }
            guard gate.isCurrent(token), presenceSeq == mySeq else { return }
            presenceSentAt = now()
            isPresenceOnline = state.online
        } catch {
            guard gate.isCurrent(token), presenceSeq == mySeq else { return }
            stopReceivingIfRefused(error)
        }
    }

    private func readPendingQueries() async {
        let token = gate.begin()
        let mySeq = overviewSeq
        let presenceAtStart = presenceSeq
        do {
            let requests = try await runTracked { [client] in try await client.fetchPendingQueries().requests }
            guard gate.isCurrent(token), overviewSeq == mySeq, presenceSeq == presenceAtStart,
                  isPresenceOnline, !isSubmittingQuery else { return }
            showOpenQueries(requests)
        } catch {
            guard gate.isCurrent(token), overviewSeq == mySeq, presenceSeq == presenceAtStart else { return }
            stopReceivingIfRefused(error)
            if !isSubmittingQuery { showOpenQueries(pendingQueries) }
        }
    }

    private func stopReceivingIfRefused(_ error: Error) {
        guard let refusal = error as? DomainError else { return }
        let refused: Bool
        switch refusal {
        case .serverRefused(let code, _):
            refused = [
                "project_forbidden",
                "forbidden",
                "http_403",
                "mobile_scope_denied",
                "readonly_device_forbidden",
                "mobile_device_required",
                "device_id_mismatch"
            ].contains(code)
        case .networkFailure(let message):
            refused = message == "HTTP 403"
        default:
            refused = false
        }
        guard refused || refusal == .unauthorized else { return }
        isPresenceOnline = false
        handleNetworkError(refusal)
    }

    private func answerable(_ requests: [PersonalDevicePendingRequest]) -> [PersonalDevicePendingRequest] {
        let current = now()
        return requests.filter { !$0.isExpired(at: current) && !answeredRequestIds.contains($0.requestId) }
    }

    private func showOpenQueries(_ requests: [PersonalDevicePendingRequest]) {
        let open = answerable(requests)
        let openIds = Set(open.map(\.requestId))
        let shownIds = Set(pendingQueries.map(\.requestId))
        let ended = pendingQueries.filter { !openIds.contains($0.requestId) }
        let endedIds = Set(ended.map(\.requestId))
        if open != pendingQueries { pendingQueries = open }
        if !ended.isEmpty {
            endedQueries = ended
        } else if !endedQueries.isEmpty, open.contains(where: { !shownIds.contains($0.requestId) }) {
            endedQueries = []
        }
        if let preview = activeConsentPreview, endedIds.contains(preview.request.requestId) { activeConsentPreview = nil }
        if let picking = activeContactPickerRequest, endedIds.contains(picking.requestId) { activeContactPickerRequest = nil }
    }

    public func prepareCalendarConsent(for request: PersonalDevicePendingRequest) {
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 일정을 공유할 수 없습니다."
            return
        }
        guard !request.isExpired(at: now()) else {
            discardExpiredRequest(request.requestId)
            return
        }
        guard case .calendarBusy(let scope) = request.scope else {
            errorBanner = "일정 조회 요청 형식이 올바르지 않습니다."
            return
        }
        refreshCalendarAuthorization()
        guard calendarAuth.canReadBusyIntervals else {
            errorBanner = calendarAuth.guidanceKo
            return
        }
        guard !selectedCalendarIds.isEmpty else {
            errorBanner = "조회할 캘린더를 하나 이상 선택하세요."
            return
        }
        do {
            let intervals = try calendarProvider.fetchBusyIntervals(
                calendarIds: selectedCalendarIds,
                scope: scope
            )
            let token = gate.begin()
            activeConsentPreview = PersonalConsentPreview(
                request: request,
                payload: .calendarBusy(intervals),
                token: token,
                windowDescription: "\(scope.startISO) ~ \(scope.endISO) (\(scope.timeZone))",
                sharedFieldLabels: ["일정 유무 시간 구간만 (제목·메모·장소 제외)"],
                sharedFieldValues: [],
                busyIntervalCount: intervals.count
            )
            errorBanner = nil
        } catch {
            errorBanner = (error as? DomainError)?.userFacingMessageKo ?? "일정 바쁨 시간대를 읽지 못했습니다."
        }
    }

    public func beginContactSelection(for request: PersonalDevicePendingRequest) {
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 연락처를 공유할 수 없습니다."
            return
        }
        guard !request.isExpired(at: now()) else {
            discardExpiredRequest(request.requestId)
            return
        }
        guard case .contactSelected = request.scope else {
            errorBanner = "연락처 조회 요청 형식이 올바르지 않습니다."
            return
        }
        activeContactPickerRequest = request
        errorBanner = nil
    }

    public func completeContactSelection(
        for request: PersonalDevicePendingRequest,
        outcome: PersonalContactPickerOutcome
    ) {
        activeContactPickerRequest = nil
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 연락처를 공유할 수 없습니다."
            return
        }
        guard !request.isExpired(at: now()) else {
            discardExpiredRequest(request.requestId)
            return
        }
        switch outcome {
        case .selected(let payload):
            let sortedKeys = payload.sortedFieldKeys
            let labels = sortedKeys.map(\.localizedLabelKo)
            let valueLines = sortedKeys.compactMap { field -> String? in
                guard let value = payload.fields[field] else { return nil }
                return "\(field.localizedLabelKo): \(value)"
            }
            let token = gate.begin()
            activeConsentPreview = PersonalConsentPreview(
                request: request,
                payload: .contactSelected(payload),
                token: token,
                windowDescription: nil,
                sharedFieldLabels: labels,
                sharedFieldValues: valueLines,
                busyIntervalCount: nil
            )
            errorBanner = nil
        case .cancelled:
            statusBanner = "연락처 선택을 취소했습니다. 공유된 항목은 0건입니다."
        case .noMatchingFields:
            errorBanner = "선택한 연락처에 요청된 필드가 없습니다. 공유된 항목은 0건입니다."
        case .restricted:
            errorBanner = "기기 정책으로 연락처 선택이 제한되어 있습니다."
        case .denied:
            errorBanner = "연락처 접근이 거부되었습니다."
        case .unavailable:
            errorBanner = "이 기기에서는 시스템 연락처 선택기를 열 수 없습니다."
        }
    }

    public func cancelConsentPreview() {
        activeConsentPreview = nil
    }

    public func confirmConsentAndSend() async {
        guard !isSubmittingQuery, let preview = activeConsentPreview else { return }
        guard canPerformMutations else {
            activeConsentPreview = nil
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 자료를 공유할 수 없습니다."
            return
        }
        guard gate.isCurrent(preview.token) else {
            activeConsentPreview = nil
            return
        }
        guard !preview.request.isExpired(at: now()) else {
            activeConsentPreview = nil
            discardExpiredRequest(preview.request.requestId)
            return
        }
        if preview.request.queryKind == .calendarBusy {
            let currentAuth = calendarProvider.authorizationState()
            calendarAuth = currentAuth
            guard currentAuth.canReadBusyIntervals else {
                invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: false)
                errorBanner = "공유 직전 캘린더 권한이 철회되어 응답을 폐기했습니다."
                return
            }
        }
        isSubmittingQuery = true
        errorBanner = nil
        defer { isSubmittingQuery = false }
        do {
            let outcome = try await runTracked { [client] in
                try await client.respondToQuery(
                    request: preview.request,
                    decision: .accepted,
                    payload: preview.payload
                )
            }
            guard gate.isCurrent(preview.token) else { return }
            overviewSeq &+= 1
            activeConsentPreview = nil
            markAnswered(preview.request.requestId)
            statusBanner = outcome.recorded
                ? "승인한 최소 범위만 전달했습니다."
                : "요청 응답 상태를 확인하세요."
        } catch {
            guard gate.isCurrent(preview.token) else { return }
            activeConsentPreview = nil
            handleQuerySubmissionError(error, requestId: preview.request.requestId)
        }
    }

    public func denyPendingQuery(_ request: PersonalDevicePendingRequest) async {
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 요청을 처리할 수 없습니다."
            return
        }
        guard !isSubmittingQuery else { return }
        guard !request.isExpired(at: now()) else {
            discardExpiredRequest(request.requestId)
            return
        }
        let token = gate.begin()
        isSubmittingQuery = true
        errorBanner = nil
        defer { isSubmittingQuery = false }
        do {
            _ = try await runTracked { [client] in
                try await client.respondToQuery(
                    request: request,
                    decision: .denied,
                    payload: nil
                )
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            if activeConsentPreview?.request.requestId == request.requestId {
                activeConsentPreview = nil
            }
            markAnswered(request.requestId)
            statusBanner = "기기 자료 조회 요청을 거절했습니다."
        } catch {
            guard gate.isCurrent(token) else { return }
            handleQuerySubmissionError(error, requestId: request.requestId)
        }
    }

    public func openActionReview(_ action: PersonalActionRecord) async {
        reviewingAction = action
        guard boundary.isStandardVerified else { return }
        let token = gate.begin()
        actionDetailSeq &+= 1
        let mySeq = actionDetailSeq
        isLoadingActionDetail = true
        defer {
            if actionDetailSeq == mySeq {
                isLoadingActionDetail = false
            }
        }
        do {
            let detailed = try await runTracked { [client] in
                try await client.fetchPersonalAction(actionId: action.actionId)
            }
            guard gate.isCurrent(token), actionDetailSeq == mySeq else { return }
            replaceAction(detailed)
            if reviewingAction?.actionId == detailed.actionId {
                reviewingAction = detailed
            }
        } catch {
            guard gate.isCurrent(token), actionDetailSeq == mySeq else { return }
            handleNetworkError(error)
        }
    }

    public func closeActionReview() {
        actionDetailSeq &+= 1
        isLoadingActionDetail = false
        reviewingAction = nil
    }

    public func confirmActionApproval(_ action: PersonalActionRecord) async {
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 외부 작업을 승인할 수 없습니다."
            return
        }
        guard action.state.isActionable else {
            errorBanner = "이미 처리된 작업입니다: \(action.state.localizedLabelKo)"
            return
        }
        guard !action.isExpired(at: now()) else {
            errorBanner = "승인 요청이 만료되었습니다."
            return
        }
        let token = gate.begin()
        busyActionId = action.actionId
        errorBanner = nil
        defer {
            isBiometricPromptActive = false
            if busyActionId == action.actionId {
                busyActionId = nil
            }
        }

        let reason = "\(action.actionKind?.localizedLabelKo ?? action.rawActionKind) 외부 작업 승인 확인"
        isBiometricPromptActive = true
        let bioResult = await biometrics.authenticate(reason: reason)
        isBiometricPromptActive = false
        guard gate.isCurrent(token), scenePhase != .background else { return }
        if case .failure(let bioError) = bioResult {
            errorBanner = bioError.userFacingMessageKo
            return
        }

        do {
            let latest = try await runTracked { [client] in
                try await client.fetchPersonalAction(actionId: action.actionId)
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(latest)
            if reviewingAction?.actionId == latest.actionId {
                reviewingAction = latest
            }
            guard latest.state.isActionable else {
                statusBanner = "다른 기기에서 이미 처리되었습니다: \(latest.state.localizedLabelKo)"
                return
            }
            guard !latest.isExpired(at: now()) else {
                errorBanner = "승인 요청이 만료되었습니다."
                return
            }
            guard action.matchesApprovalBinding(latest) else {
                errorBanner = "승인 직전 계정 또는 작업 내용이 변경되어 승인을 중단했습니다. 내용을 다시 확인하세요."
                return
            }
            let approved = try await runTracked { [client] in
                try await client.approvePersonalAction(latest)
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(approved)
            if reviewingAction?.actionId == approved.actionId {
                reviewingAction = approved
            }
            statusBanner = "외부 작업을 승인했습니다: \(approved.state.localizedLabelKo)"
        } catch {
            guard gate.isCurrent(token) else { return }
            if isConflictError(error) {
                if let converged = try? await client.fetchPersonalAction(actionId: action.actionId),
                   gate.isCurrent(token) {
                    overviewSeq &+= 1
                    replaceAction(converged)
                    if reviewingAction?.actionId == converged.actionId {
                        reviewingAction = converged
                    }
                    statusBanner = "최신 서버 상태로 갱신했습니다: \(converged.state.localizedLabelKo)"
                    return
                }
            }
            handleNetworkError(error)
        }
    }

    public func executeAction(_ action: PersonalActionRecord) async {
        guard canExecuteAction(action) else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "현재 권한 또는 작업 상태에서는 외부 작업을 실행할 수 없습니다."
            return
        }
        let token = gate.begin()
        busyActionId = action.actionId
        errorBanner = nil
        defer {
            if busyActionId == action.actionId {
                busyActionId = nil
            }
        }
        do {
            let latest = try await runTracked { [client] in
                try await client.fetchPersonalAction(actionId: action.actionId)
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(latest)
            if reviewingAction?.actionId == latest.actionId {
                reviewingAction = latest
            }
            guard canExecuteAction(latest) else {
                errorBanner = "실행 직전 작업 상태가 변경되어 실행을 중단했습니다."
                return
            }
            guard action.matchesApprovalBinding(latest) else {
                errorBanner = "실행 직전 승인 정보가 변경되어 실행을 중단했습니다."
                return
            }
            let outcome = try await runTracked { [client] in
                try await client.executePersonalAction(latest)
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(outcome.action)
            if reviewingAction?.actionId == outcome.action.actionId {
                reviewingAction = outcome.action
            }
            if outcome.reconcileRequired || outcome.state == .outcomeUncertain {
                errorBanner = "실행 결과를 확정하지 못했습니다. 자동 재실행하지 말고 결과 확인을 실행하세요."
            } else if outcome.ok {
                statusBanner = "외부 작업을 실행했습니다: \(outcome.state.localizedLabelKo)"
            } else {
                errorBanner = "외부 작업 실행에 실패했습니다: \(outcome.outcomeCode ?? outcome.rawState)"
            }
        } catch {
            guard gate.isCurrent(token) else { return }
            handleNetworkError(error)
        }
    }

    public func reconcileAction(_ action: PersonalActionRecord, providerResultId: String? = nil) async {
        guard canReconcileAction(action) else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "결과 확인은 불확실 상태의 작업에서만 실행할 수 있습니다."
            return
        }
        let token = gate.begin()
        busyActionId = action.actionId
        errorBanner = nil
        defer {
            if busyActionId == action.actionId {
                busyActionId = nil
            }
        }
        do {
            let outcome = try await runTracked { [client] in
                try await client.reconcilePersonalAction(
                    actionId: action.actionId,
                    providerResultId: providerResultId
                )
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(outcome.action)
            if reviewingAction?.actionId == outcome.action.actionId {
                reviewingAction = outcome.action
            }
            if outcome.reconciled {
                statusBanner = "실행 결과를 확인했습니다: \(outcome.state.localizedLabelKo)"
            } else {
                errorBanner = "아직 외부 결과를 확정하지 못했습니다. 잠시 후 다시 확인하세요."
            }
        } catch {
            guard gate.isCurrent(token) else { return }
            handleNetworkError(error)
        }
    }

    public func loadActionAudit(_ actionId: String) async {
        guard canPerformMutations, capabilities.schemaVerified, capabilities.assistAction == .available else {
            errorBanner = "변경 기록을 조회할 권한이 없습니다."
            return
        }
        let token = gate.begin()
        isLoadingAudit = true
        defer { isLoadingAudit = false }
        do {
            let entries = try await runTracked { [client] in
                try await client.fetchPersonalActionAudit(actionId: actionId)
            }
            guard gate.isCurrent(token) else { return }
            actionAuditById[actionId] = entries
        } catch {
            guard gate.isCurrent(token) else { return }
            handleNetworkError(error)
        }
    }

    public func rejectAction(_ action: PersonalActionRecord, reason: String? = nil) async {
        guard canPerformMutations else {
            gate.recordDiscard(.scopeBlocked)
            errorBanner = "보기 전용 또는 권한 미확인 기기에서는 외부 작업을 거절할 수 없습니다."
            return
        }
        guard action.state.isActionable else {
            errorBanner = "이미 처리된 작업입니다: \(action.state.localizedLabelKo)"
            return
        }
        let token = gate.begin()
        busyActionId = action.actionId
        errorBanner = nil
        defer {
            if busyActionId == action.actionId {
                busyActionId = nil
            }
        }
        do {
            let latest = try await runTracked { [client] in
                try await client.fetchPersonalAction(actionId: action.actionId)
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(latest)
            if reviewingAction?.actionId == latest.actionId {
                reviewingAction = latest
            }
            guard latest.state.isActionable else {
                statusBanner = "다른 기기에서 이미 처리되었습니다: \(latest.state.localizedLabelKo)"
                return
            }
            let rejected = try await runTracked { [client] in
                try await client.rejectPersonalAction(actionId: latest.actionId, reason: reason)
            }
            guard gate.isCurrent(token) else { return }
            overviewSeq &+= 1
            replaceAction(rejected)
            if reviewingAction?.actionId == rejected.actionId {
                reviewingAction = rejected
            }
            statusBanner = "외부 작업을 거절했습니다."
        } catch {
            guard gate.isCurrent(token) else { return }
            handleNetworkError(error)
        }
    }

    public func refreshWebHandoffStatus(sessionId: String? = nil) async {
        if let sessionId {
            trackedWebSessionId = sessionId
        }
        guard boundary.profileId != nil, !boundary.requiresRepair else {
            webHandoffStatus = .ownerHostGuidance(capability: .unverified)
            return
        }
        let currentCapability: PersonalCapabilityState = capabilities.schemaVerified
            ? capabilities.webHandoff
            : .unverified
        guard currentCapability == .available else {
            handoffSeq &+= 1
            isRefreshingHandoff = false
            webHandoffStatus = .ownerHostGuidance(
                capability: currentCapability,
                webSessionId: trackedWebSessionId
            )
            return
        }
        let token = gate.begin()
        handoffSeq &+= 1
        let mySeq = handoffSeq
        isRefreshingHandoff = true
        defer {
            if handoffSeq == mySeq {
                isRefreshingHandoff = false
            }
        }
        let targetSessionId = trackedWebSessionId
        do {
            let latest = try await runTracked { [client] in
                try await client.fetchWebHandoffStatus(
                    sessionId: targetSessionId,
                    capability: currentCapability
                )
            }
            guard gate.isCurrent(token), handoffSeq == mySeq else { return }
            webHandoffStatus = latest
        } catch {
            guard gate.isCurrent(token), handoffSeq == mySeq else { return }
            let fallbackCapability: PersonalCapabilityState = capabilities.schemaVerified
                ? capabilities.webHandoff
                : .unverified
            webHandoffStatus = .ownerHostGuidance(
                capability: fallbackCapability,
                webSessionId: trackedWebSessionId
            )
        }
    }

    private func invalidateAndDiscard(reason: PersonalDiscardReason, clearLoadedState: Bool) {
        gate.invalidate(reason: reason)
        overviewSeq &+= 1
        presenceSeq &+= 1
        handoffSeq &+= 1
        actionDetailSeq &+= 1
        for cancel in activeCancels.values {
            cancel()
        }
        activeCancels.removeAll()
        activeConsentPreview = nil
        activeContactPickerRequest = nil
        reviewingAction = nil
        isBiometricPromptActive = false
        activeOverviewCount = 0
        isLoading = false
        isSubmittingQuery = false
        isRefreshingHandoff = false
        isLoadingActionDetail = false
        isLoadingAudit = false
        busyActionId = nil
        if clearLoadedState {
            capabilities = .unverified
            connections = []
            pendingQueries = []
            endedQueries = []
            answeredRequestIds = []
            presenceSentAt = nil
            actions = []
            actionAuditById = [:]
            deviceId = nil
            isPresenceOnline = false
            webHandoffStatus = .ownerHostGuidance(capability: .unverified)
            statusBanner = nil
            errorBanner = nil
        }
    }

    private func markAnswered(_ requestId: String) {
        answeredRequestIds.insert(requestId)
        pendingQueries.removeAll { $0.requestId == requestId }
        endedQueries.removeAll { $0.requestId == requestId }
    }

    private func discardExpiredRequest(_ requestId: String) {
        gate.recordDiscard(.timedOut)
        endedQueries = pendingQueries.filter { $0.requestId == requestId }
        pendingQueries.removeAll { $0.requestId == requestId }
        if activeConsentPreview?.request.requestId == requestId {
            activeConsentPreview = nil
        }
        errorBanner = "요청 시간이 만료되어 응답을 폐기했습니다."
    }

    private func replaceAction(_ updated: PersonalActionRecord) {
        if let idx = actions.firstIndex(where: { $0.actionId == updated.actionId }) {
            actions[idx] = updated
        } else {
            actions.insert(updated, at: 0)
        }
    }

    private func isConflictError(_ error: Error) -> Bool {
        guard let domain = error as? DomainError else { return false }
        if case .serverRefused(let code, _) = domain {
            return code == "conflict"
                || code == "already_decided"
                || code == "permission_changed"
                || code == "action_not_pending"
                || code == "calendar_conflict_reconfirm_required"
        }
        return false
    }

    private func handleQuerySubmissionError(_ error: Error, requestId: String) {
        if let domain = error as? DomainError {
            switch domain {
            case .serverRefused(let code, _):
                if code == "permission_changed" || code == "readonly_device_forbidden" || code == "device_id_mismatch" {
                    invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: false)
                    pendingQueries.removeAll { $0.requestId == requestId }
                    errorBanner = "권한이 변경되거나 철회되어 응답을 폐기했습니다."
                    return
                }
                if code == "duplicate_response" {
                    markAnswered(requestId)
                    errorBanner = "이미 답한 질문이에요. 다시 보내지 않았어요."
                    return
                }
                if code == "request_expired" || code == "request_not_found" {
                    discardExpiredRequest(requestId)
                    return
                }
            case .unauthorized:
                invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: true)
                errorBanner = "기기 인증이 만료되어 진행 중인 응답을 폐기했습니다."
                return
            default:
                break
            }
        }
        handleNetworkError(error)
    }

    private func handleNetworkError(_ error: Error) {
        if error is CancellationError || Task.isCancelled { return }
        if let domain = error as? DomainError {
            switch domain {
            case .unauthorized:
                invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: true)
            case .serverRefused(let code, _) where OptionalRead.isAuthFailure(code: code):
                invalidateAndDiscard(reason: .permissionRevoked, clearLoadedState: true)
            default:
                break
            }
            errorBanner = domain.userFacingMessageKo
            return
        }
        errorBanner = "서버와 통신하지 못했습니다. 연결 상태를 확인하세요."
    }

    private func runTracked<T: Sendable>(
        _ operation: @escaping @Sendable () async throws -> T
    ) async throws -> T {
        let id = UUID()
        let task = Task<T, Error> {
            try await operation()
        }
        activeCancels[id] = { task.cancel() }
        return try await withTaskCancellationHandler {
            defer { activeCancels[id] = nil }
            return try await task.value
        } onCancel: {
            task.cancel()
        }
    }
}
