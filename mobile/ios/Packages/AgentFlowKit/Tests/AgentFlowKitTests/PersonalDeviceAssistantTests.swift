@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private final class StubCalendarBusyProvider: PersonalCalendarBusyProviding, @unchecked Sendable {
    var authState: PersonalCalendarAuthorizationState
    var requestedAuthState: PersonalCalendarAuthorizationState
    var calendars: [PersonalCalendarDescriptor]
    var intervalsToReturn: [PersonalBusyInterval]
    var fetchCallCount = 0

    init(
        authState: PersonalCalendarAuthorizationState = .fullAccess,
        requestedAuthState: PersonalCalendarAuthorizationState? = nil,
        calendars: [PersonalCalendarDescriptor] = [
            PersonalCalendarDescriptor(id: "cal-work", title: "업무", sourceTitle: "iCloud")
        ],
        intervalsToReturn: [PersonalBusyInterval] = []
    ) {
        self.authState = authState
        self.requestedAuthState = requestedAuthState ?? authState
        self.calendars = calendars
        self.intervalsToReturn = intervalsToReturn
    }

    func authorizationState() -> PersonalCalendarAuthorizationState { authState }

    func requestAccess() async -> PersonalCalendarAuthorizationState {
        authState = requestedAuthState
        return authState
    }

    func availableCalendars() -> [PersonalCalendarDescriptor] {
        authState.canReadBusyIntervals ? calendars : []
    }

    func fetchBusyIntervals(
        calendarIds: Set<String>,
        scope: PersonalCalendarBusyScope
    ) throws -> [PersonalBusyInterval] {
        fetchCallCount += 1
        guard authState.canReadBusyIntervals else {
            throw DomainError.serverRefused(code: "calendar_denied", message: authState.guidanceKo)
        }
        return intervalsToReturn
    }
}

private final class StubBiometricAuth: BiometricAuthenticator, @unchecked Sendable {
    var result: Result<Void, DomainError>
    var callCount = 0
    var onAuthenticate: (@Sendable () async -> Void)?

    init(result: Result<Void, DomainError> = .success(())) {
        self.result = result
    }

    func authenticate(reason: String) async -> Result<Void, DomainError> {
        callCount += 1
        if let onAuthenticate {
            await onAuthenticate()
        }
        return result
    }
}

private actor MockPersonalDeviceClient: PersonalDeviceClientProtocol {
    var overview = PersonalOverviewPayload(
        capabilities: PersonalCapabilitiesSnapshot(
            schemaVerified: true,
            connectorRead: .available,
            webRead: .available,
            webHandoff: .available,
            deviceQuery: .available,
            assistAction: .available
        ),
        connections: [
            PersonalConnectionAccessSummary(
                id: "conn-gmail",
                label: "개인 메일",
                serviceKind: "gmail",
                readStatusLabelKo: "조회 허용",
                approvalStatusLabelKo: "승인 가능",
                isHealthy: true
            )
        ],
        pendingQueries: [],
        actions: [],
        webHandoffStatus: .ownerHostGuidance(capability: .available),
        deviceId: "dev-ios-1"
    )
    var actionById: [String: PersonalActionRecord] = [:]
    var respondCallCount = 0
    var lastRespondedDecision: PersonalDeviceDecision?
    var lastRespondedPayload: PersonalDeviceResponsePayload?
    var presenceCallCount = 0
    var approveCallCount = 0
    var rejectCallCount = 0
    var fetchActionCallCount = 0
    var handoffStatusCallCount = 0
    var overviewDelayNs: UInt64 = 0
    var respondError: Error?
    var overviewError: Error?
    var respondDelayNs: UInt64 = 0
    var webHandoffResult: PersonalWebHandoffStatus = .ownerHostGuidance(capability: .available)

    func setOverview(_ next: PersonalOverviewPayload) { overview = next }
    func setOverviewDelayNs(_ ns: UInt64) { overviewDelayNs = ns }
    func setAction(_ action: PersonalActionRecord) { actionById[action.actionId] = action }
    func setRespondError(_ error: Error?) { respondError = error }
    func setOverviewError(_ error: Error?) { overviewError = error }
    func setRespondDelayNs(_ ns: UInt64) { respondDelayNs = ns }
    func setWebHandoffResult(_ status: PersonalWebHandoffStatus) { webHandoffResult = status }

    func fetchOverview(webSessionId: String?) async throws -> PersonalOverviewPayload {
        if overviewDelayNs > 0 {
            try await Task.sleep(nanoseconds: overviewDelayNs)
        }
        if let overviewError {
            throw overviewError
        }
        return overview
    }

    func updatePresence(
        online: Bool,
        supportedKinds: [PersonalQueryKind],
        ttlSecs: UInt64
    ) async throws -> PersonalDevicePresenceState {
        presenceCallCount += 1
        return PersonalDevicePresenceState(
            deviceId: overview.deviceId ?? "dev-ios-1",
            online: online,
            supportedKinds: supportedKinds
        )
    }

    func fetchPendingQueries() async throws -> (deviceId: String, requests: [PersonalDevicePendingRequest]) {
        (overview.deviceId ?? "dev-ios-1", overview.pendingQueries)
    }

    func respondToQuery(
        request: PersonalDevicePendingRequest,
        decision: PersonalDeviceDecision,
        payload: PersonalDeviceResponsePayload?
    ) async throws -> PersonalDeviceRespondOutcome {
        respondCallCount += 1
        lastRespondedDecision = decision
        lastRespondedPayload = payload
        if respondDelayNs > 0 {
            try await Task.sleep(nanoseconds: respondDelayNs)
        }
        if let respondError {
            throw respondError
        }
        return PersonalDeviceRespondOutcome(
            recorded: true,
            requestId: request.requestId,
            status: decision.rawValue
        )
    }

    func fetchPersonalActions() async throws -> [PersonalActionRecord] {
        Array(actionById.values)
    }

    func fetchPersonalAction(actionId: String) async throws -> PersonalActionRecord {
        fetchActionCallCount += 1
        guard let found = actionById[actionId] else {
            throw DomainError.serverRefused(code: "not_found", message: "action not found")
        }
        return found
    }

    func fetchPersonalActionAudit(actionId: String) async throws -> [PersonalActionAuditEntry] {
        []
    }

    func approvePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionRecord {
        approveCallCount += 1
        let updated = PersonalActionRecord(
            actionId: action.actionId,
            approvalId: action.approvalId,
            owner: action.owner,
            deviceScope: action.deviceScope,
            botId: action.botId,
            conversationId: action.conversationId,
            connectionId: action.connectionId,
            connectorId: action.connectorId,
            serviceKind: action.serviceKind,
            accountId: action.accountId,
            actionKind: action.actionKind,
            rawActionKind: action.rawActionKind,
            state: .approved,
            rawState: "approved",
            canonicalPayloadSha256: action.canonicalPayloadSha256,
            effectFingerprint: action.effectFingerprint,
            effectId: action.effectId,
            permissionVersion: action.permissionVersion,
            policyEpoch: action.policyEpoch,
            expiresAtMs: action.expiresAtMs,
            confirmRepeat: action.confirmRepeat,
            targetRef: action.targetRef,
            previewSummaryLines: action.previewSummaryLines,
            approvedAtMs: Int64(Date().timeIntervalSince1970 * 1000),
            approvedBy: "mobile:standard:dev-ios-1",
            approvedDevice: "mobile:dev-ios-1",
            completedAtMs: nil,
            outcomeCode: "approved",
            externalRef: nil,
            createdAtMs: action.createdAtMs,
            updatedAtMs: Int64(Date().timeIntervalSince1970 * 1000)
        )
        actionById[action.actionId] = updated
        return updated
    }

    func executePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionExecutionOutcome {
        let updated = PersonalActionRecord(
            actionId: action.actionId,
            approvalId: action.approvalId,
            owner: action.owner,
            deviceScope: action.deviceScope,
            botId: action.botId,
            conversationId: action.conversationId,
            connectionId: action.connectionId,
            connectorId: action.connectorId,
            serviceKind: action.serviceKind,
            accountId: action.accountId,
            actionKind: action.actionKind,
            rawActionKind: action.rawActionKind,
            state: .succeeded,
            rawState: "succeeded",
            canonicalPayloadSha256: action.canonicalPayloadSha256,
            effectFingerprint: action.effectFingerprint,
            effectId: action.effectId,
            permissionVersion: action.permissionVersion,
            policyEpoch: action.policyEpoch,
            expiresAtMs: action.expiresAtMs,
            confirmRepeat: action.confirmRepeat,
            targetRef: action.targetRef,
            previewSummaryLines: action.previewSummaryLines,
            approvedAtMs: action.approvedAtMs,
            approvedBy: action.approvedBy,
            approvedDevice: action.approvedDevice,
            completedAtMs: Int64(Date().timeIntervalSince1970 * 1000),
            outcomeCode: "ok",
            externalRef: "ext-1",
            createdAtMs: action.createdAtMs,
            updatedAtMs: Int64(Date().timeIntervalSince1970 * 1000)
        )
        actionById[action.actionId] = updated
        return PersonalActionExecutionOutcome(
            ok: true,
            reconcileRequired: false,
            state: .succeeded,
            rawState: "succeeded",
            actionId: updated.actionId,
            effectId: updated.effectId,
            externalRef: updated.externalRef,
            externalLink: nil,
            confirmedStart: nil,
            confirmedEnd: nil,
            outcomeCode: "ok",
            action: updated,
            httpStatus: 200
        )
    }

    func reconcilePersonalAction(actionId: String, providerResultId: String?) async throws -> PersonalActionReconciliationOutcome {
        let base = try await fetchPersonalAction(actionId: actionId)
        let updated = PersonalActionRecord(
            actionId: base.actionId,
            approvalId: base.approvalId,
            owner: base.owner,
            deviceScope: base.deviceScope,
            botId: base.botId,
            conversationId: base.conversationId,
            connectionId: base.connectionId,
            connectorId: base.connectorId,
            serviceKind: base.serviceKind,
            accountId: base.accountId,
            actionKind: base.actionKind,
            rawActionKind: base.rawActionKind,
            state: .succeeded,
            rawState: "succeeded",
            canonicalPayloadSha256: base.canonicalPayloadSha256,
            effectFingerprint: base.effectFingerprint,
            effectId: base.effectId,
            permissionVersion: base.permissionVersion,
            policyEpoch: base.policyEpoch,
            expiresAtMs: base.expiresAtMs,
            confirmRepeat: base.confirmRepeat,
            targetRef: base.targetRef,
            previewSummaryLines: base.previewSummaryLines,
            approvedAtMs: base.approvedAtMs,
            approvedBy: base.approvedBy,
            approvedDevice: base.approvedDevice,
            completedAtMs: Int64(Date().timeIntervalSince1970 * 1000),
            outcomeCode: "reconciled_ok",
            externalRef: providerResultId ?? "ext-reconciled",
            createdAtMs: base.createdAtMs,
            updatedAtMs: Int64(Date().timeIntervalSince1970 * 1000)
        )
        actionById[actionId] = updated
        return PersonalActionReconciliationOutcome(
            reconciled: true,
            state: .succeeded,
            rawState: "succeeded",
            actionId: updated.actionId,
            effectId: updated.effectId,
            externalRef: updated.externalRef,
            externalLink: nil,
            confirmedStart: nil,
            confirmedEnd: nil,
            outcomeCode: "reconciled_ok",
            action: updated,
            httpStatus: 200
        )
    }

    func rejectPersonalAction(actionId: String, reason: String?) async throws -> PersonalActionRecord {
        rejectCallCount += 1
        let base = try await fetchPersonalAction(actionId: actionId)
        let updated = PersonalActionRecord(
            actionId: base.actionId,
            approvalId: base.approvalId,
            owner: base.owner,
            deviceScope: base.deviceScope,
            botId: base.botId,
            conversationId: base.conversationId,
            connectionId: base.connectionId,
            connectorId: base.connectorId,
            serviceKind: base.serviceKind,
            accountId: base.accountId,
            actionKind: base.actionKind,
            rawActionKind: base.rawActionKind,
            state: .rejected,
            rawState: "rejected",
            canonicalPayloadSha256: base.canonicalPayloadSha256,
            effectFingerprint: base.effectFingerprint,
            effectId: base.effectId,
            permissionVersion: base.permissionVersion,
            policyEpoch: base.policyEpoch,
            expiresAtMs: base.expiresAtMs,
            confirmRepeat: base.confirmRepeat,
            targetRef: base.targetRef,
            previewSummaryLines: base.previewSummaryLines,
            approvedAtMs: nil,
            approvedBy: nil,
            approvedDevice: nil,
            completedAtMs: Int64(Date().timeIntervalSince1970 * 1000),
            outcomeCode: "rejected",
            externalRef: nil,
            createdAtMs: base.createdAtMs,
            updatedAtMs: Int64(Date().timeIntervalSince1970 * 1000)
        )
        actionById[actionId] = updated
        return updated
    }

    func fetchWebHandoffStatus(
        sessionId: String?,
        capability: PersonalCapabilityState
    ) async throws -> PersonalWebHandoffStatus {
        handoffStatusCallCount += 1
        return webHandoffResult
    }
}

final class PersonalDeviceAssistantTests: XCTestCase {
    private func makeStandardBoundary(profileId: String = "host-1") -> PersonalDeviceBoundaryKey {
        PersonalDeviceBoundaryKey(
            profileId: profileId,
            environmentId: "env-1",
            baseURL: "https://desk.tailnet.ts.net",
            scope: .standard,
            pairedGeneration: 1,
            requiresRepair: false
        )
    }

    private func makeReadOnlyBoundary() -> PersonalDeviceBoundaryKey {
        PersonalDeviceBoundaryKey(
            profileId: "host-1",
            environmentId: "env-1",
            baseURL: "https://desk.tailnet.ts.net",
            scope: .readonly,
            pairedGeneration: 1,
            requiresRepair: false
        )
    }

    private func makeCalendarRequest(
        id: String = "req-cal-1",
        expiresAt: Date = Date().addingTimeInterval(600)
    ) -> PersonalDevicePendingRequest {
        let start = Date(timeIntervalSince1970: 1_800_000_000)
        let end = start.addingTimeInterval(7200)
        return PersonalDevicePendingRequest(
            requestId: id,
            deviceId: "dev-ios-1",
            botId: "bot-assistant",
            conversationId: "conv-1",
            queryKind: .calendarBusy,
            scope: .calendarBusy(PersonalCalendarBusyScope(
                timeZone: "Asia/Seoul",
                startISO: "2027-01-15T09:00:00+09:00",
                endISO: "2027-01-15T11:00:00+09:00",
                startDate: start,
                endDate: end
            )),
            expiresAtISO: "2027-01-15T11:10:00Z",
            expiresAt: expiresAt,
            permissionVersion: 1
        )
    }

    private func makeContactRequest(
        id: String = "req-contact-1",
        fields: [PersonalContactField] = [.displayName, .phone]
    ) -> PersonalDevicePendingRequest {
        PersonalDevicePendingRequest(
            requestId: id,
            deviceId: "dev-ios-1",
            botId: "bot-assistant",
            conversationId: "conv-1",
            queryKind: .contactSelected,
            scope: .contactSelected(PersonalContactSelectedScope(allowedFields: fields)),
            expiresAtISO: "2027-01-15T11:10:00Z",
            expiresAt: Date().addingTimeInterval(600),
            permissionVersion: 1
        )
    }

    private func makeAction(
        id: String = "act-1",
        state: PersonalActionState = .pendingApproval,
        approvalId: String? = "appr-1",
        accountId: String = "owner@example.com",
        permissionVersion: Int64 = 1,
        approvedDevice: String? = nil,
        previewSummaryLines: [String] = ["to: recipient@example.com", "subject: 일정 확인", "body: 내일 오전 10시에 가능합니다."]
    ) -> PersonalActionRecord {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        return PersonalActionRecord(
            actionId: id,
            approvalId: approvalId,
            owner: "owner-1",
            deviceScope: "any_standard_mobile",
            botId: "bot-assistant",
            conversationId: "conv-1",
            connectionId: "conn-gmail",
            connectorId: "gmail",
            serviceKind: "gmail",
            accountId: accountId,
            actionKind: .mailSend,
            rawActionKind: "mail.send",
            state: state,
            rawState: state.rawValue,
            canonicalPayloadSha256: "sha256-abc",
            effectFingerprint: "fp-1",
            effectId: "eff-1",
            permissionVersion: permissionVersion,
            policyEpoch: 1,
            expiresAtMs: nowMs + 300_000,
            confirmRepeat: false,
            targetRef: "recipient@example.com",
            previewSummaryLines: previewSummaryLines,
            approvedAtMs: nil,
            approvedBy: nil,
            approvedDevice: approvedDevice,
            completedAtMs: nil,
            outcomeCode: state == .approved ? "approved" : nil,
            externalRef: nil,
            createdAtMs: nowMs,
            updatedAtMs: nowMs
        )
    }

    func testCalendarAuthorizationStatesDistinguishedExplicitly() {
        let allStates: [PersonalCalendarAuthorizationState] = [
            .fullAccess, .writeOnly, .limited, .denied, .restricted, .notDetermined
        ]
        let labels = Set(allStates.map(\.localizedLabelKo))
        XCTAssertEqual(labels.count, 6)
        XCTAssertTrue(PersonalCalendarAuthorizationState.fullAccess.canReadBusyIntervals)
        XCTAssertTrue(PersonalCalendarAuthorizationState.limited.canReadBusyIntervals)
        XCTAssertFalse(PersonalCalendarAuthorizationState.writeOnly.canReadBusyIntervals)
        XCTAssertFalse(PersonalCalendarAuthorizationState.denied.canReadBusyIntervals)
        XCTAssertFalse(PersonalCalendarAuthorizationState.restricted.canReadBusyIntervals)
        XCTAssertFalse(PersonalCalendarAuthorizationState.notDetermined.canReadBusyIntervals)
    }

    func testContactSanitizerExtractsOnlyRequestedFieldsAndRedactsLogs() {
        let candidate = PersonalRawContactCandidate(
            displayName: "  김민수\u{0007} ",
            phone: "010-1234-5678",
            email: "secret-unrequested@example.com",
            organization: "비공개 조직"
        )
        let outcome = PersonalContactSanitizer.extractAllowedFields(
            from: candidate,
            allowedFields: [.displayName, .phone]
        )
        guard case .selected(let payload) = outcome else {
            return XCTFail("Expected selected payload")
        }
        XCTAssertEqual(payload.fields[.displayName], "김민수")
        XCTAssertEqual(payload.fields[.phone], "010-1234-5678")
        XCTAssertNil(payload.fields[.email])
        XCTAssertNil(payload.fields[.organization])
        XCTAssertFalse(String(describing: payload).contains("김민수"))
        XCTAssertFalse(String(describing: payload).contains("010-1234-5678"))
        XCTAssertFalse(String(reflecting: candidate).contains("secret-unrequested"))

        let emptyOutcome = PersonalContactSanitizer.extractAllowedFields(
            from: PersonalRawContactCandidate(displayName: "   ", phone: nil),
            allowedFields: [.phone]
        )
        XCTAssertEqual(emptyOutcome, .noMatchingFields)
    }

    func testBusyIntervalRedactsDebugAndLockscreenOutput() throws {
        let start = Date(timeIntervalSince1970: 1_800_000_000)
        let end = start.addingTimeInterval(1800)
        let interval = try XCTUnwrap(PersonalBusyInterval(start: start, end: end))
        XCTAssertEqual(interval.description, "PersonalBusyInterval(redacted)")
        XCTAssertEqual(interval.debugDescription, "PersonalBusyInterval(redacted)")
        XCTAssertNil(PersonalBusyInterval(start: end, end: start))
    }

    @MainActor
    func testReadOnlyAndUnverifiedScopeBlocksAllSharesAndApprovals() async {
        let client = MockPersonalDeviceClient()
        let bio = StubBiometricAuth()
        let calProvider = StubCalendarBusyProvider()
        let store = PersonalDeviceStore(
            boundary: makeReadOnlyBoundary(),
            client: client,
            calendarProvider: calProvider,
            biometrics: bio
        )

        await store.setPresenceOnline(true)
        store.prepareCalendarConsent(for: makeCalendarRequest())
        store.beginContactSelection(for: makeContactRequest())
        await store.denyPendingQuery(makeCalendarRequest())
        await store.confirmActionApproval(makeAction())
        await store.rejectAction(makeAction(), reason: "test")

        let presenceCalls = await client.presenceCallCount
        let respondCalls = await client.respondCallCount
        let approveCalls = await client.approveCallCount
        let rejectCalls = await client.rejectCallCount
        XCTAssertEqual(presenceCalls, 0)
        XCTAssertEqual(respondCalls, 0)
        XCTAssertEqual(approveCalls, 0)
        XCTAssertEqual(rejectCalls, 0)
        XCTAssertEqual(bio.callCount, 0)
        XCTAssertEqual(calProvider.fetchCallCount, 0)
        XCTAssertNil(store.activeConsentPreview)
    }

    @MainActor
    func testConsentPreviewAndStaleResponseDiscardOnBackgroundRevokeDisconnectHostSwitchAndTimeout() async throws {
        let client = MockPersonalDeviceClient()
        let start = Date(timeIntervalSince1970: 1_800_000_000)
        let busy = try XCTUnwrap(PersonalBusyInterval(start: start.addingTimeInterval(600), end: start.addingTimeInterval(2400)))
        let calProvider = StubCalendarBusyProvider(intervalsToReturn: [busy])
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: calProvider,
            biometrics: StubBiometricAuth()
        )
        let req = makeCalendarRequest()
        await client.setOverview(PersonalOverviewPayload(
            capabilities: PersonalCapabilitiesSnapshot(
                schemaVerified: true,
                connectorRead: .available,
                webRead: .available,
                webHandoff: .available,
                deviceQuery: .available,
                assistAction: .available
            ),
            connections: [],
            pendingQueries: [req],
            actions: [],
            webHandoffStatus: .ownerHostGuidance(capability: .available),
            deviceId: "dev-ios-1"
        ))
        await store.refreshOverview()
        XCTAssertEqual(store.pendingQueries.count, 1)

        store.prepareCalendarConsent(for: req)
        let preview = try XCTUnwrap(store.activeConsentPreview)
        XCTAssertEqual(preview.request.botId, "bot-assistant")
        XCTAssertEqual(preview.busyIntervalCount, 1)

        store.observeScenePhase(isActive: false)
        XCTAssertNil(store.activeConsentPreview)
        XCTAssertEqual(store.gate.lastDiscardReason, .sceneBackgrounded)

        store.observeScenePhase(isActive: true)
        store.prepareCalendarConsent(for: req)
        XCTAssertNotNil(store.activeConsentPreview)
        calProvider.authState = .denied
        await store.confirmConsentAndSend()
        let callsAfterRevoke = await client.respondCallCount
        XCTAssertEqual(callsAfterRevoke, 0)
        XCTAssertEqual(store.gate.lastDiscardReason, .permissionRevoked)

        calProvider.authState = .fullAccess
        store.refreshCalendarAuthorization()
        let expiredReq = makeCalendarRequest(id: "req-expired", expiresAt: Date().addingTimeInterval(-10))
        store.prepareCalendarConsent(for: expiredReq)
        XCTAssertNil(store.activeConsentPreview)
        XCTAssertEqual(store.gate.lastDiscardReason, .timedOut)

        let otherProfile = RemoteHostProfile(
            id: "host-2",
            label: "Other Host",
            baseURL: URL(string: "https://other.tailnet.ts.net")!,
            scope: .standard
        )
        let hostSwitchedState = ConnectionState(
            profiles: [otherProfile],
            activeProfileId: otherProfile.id
        )
        store.observeConnection(hostSwitchedState)
        XCTAssertEqual(store.gate.lastDiscardReason, .hostSwitched)
        XCTAssertTrue(store.pendingQueries.isEmpty)

        let disconnectedState = ConnectionState(activeProfileId: nil, requiresRepair: true)
        store.observeConnection(disconnectedState)
        XCTAssertEqual(store.gate.lastDiscardReason, .deviceDisconnected)
    }

    @MainActor
    func testActionApprovalRefetchesBeforeConfirmAndConvergesAcrossTwoDevices() async {
        let client = MockPersonalDeviceClient()
        let pendingAction = makeAction(id: "act-two-dev", state: .pendingApproval)
        let resolvedOnDeviceA = makeAction(
            id: "act-two-dev",
            state: .approved,
            approvedDevice: "mobile:device-a"
        )
        await client.setAction(resolvedOnDeviceA)
        await client.setOverview(PersonalOverviewPayload(
            capabilities: PersonalCapabilitiesSnapshot(
                schemaVerified: true,
                connectorRead: .available,
                webRead: .available,
                webHandoff: .available,
                deviceQuery: .available,
                assistAction: .available
            ),
            connections: [],
            pendingQueries: [],
            actions: [pendingAction],
            webHandoffStatus: .ownerHostGuidance(capability: .available),
            deviceId: "dev-ios-b"
        ))

        let bio = StubBiometricAuth(result: .success(()))
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: bio
        )
        await store.refreshOverview()
        XCTAssertEqual(store.actions.first?.state, .pendingApproval)

        await store.confirmActionApproval(pendingAction)

        XCTAssertEqual(bio.callCount, 1)
        let refetchCalls = await client.fetchActionCallCount
        let approveCalls = await client.approveCallCount
        XCTAssertEqual(refetchCalls, 1)
        XCTAssertEqual(approveCalls, 0)
        XCTAssertEqual(store.actions.first?.state, .approved)
        XCTAssertEqual(store.actions.first?.approvedDevice, "mobile:device-a")
    }

    @MainActor
    func testBiometricFailureBlocksActionApprovalWithZeroServerCalls() async {
        let client = MockPersonalDeviceClient()
        let pendingAction = makeAction(id: "act-bio-fail", state: .pendingApproval)
        await client.setAction(pendingAction)
        let bio = StubBiometricAuth(result: .failure(.biometricFailed("cancelled")))
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: bio
        )

        await store.confirmActionApproval(pendingAction)

        XCTAssertEqual(bio.callCount, 1)
        let refetchCalls = await client.fetchActionCallCount
        let approveCalls = await client.approveCallCount
        XCTAssertEqual(refetchCalls, 0)
        XCTAssertEqual(approveCalls, 0)
    }

    @MainActor
    func testCancelledOverviewStaysQuietAndRejectedSignInDiscardsState() async {
        let client = MockPersonalDeviceClient()
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: StubBiometricAuth()
        )
        await store.refreshOverview()

        await client.setOverviewError(CancellationError())
        await store.refreshOverview()
        XCTAssertNil(store.errorBanner)
        XCTAssertFalse(store.connections.isEmpty)
        XCTAssertFalse(store.isLoading)

        await client.setOverviewError(DomainError.networkFailure("cut off"))
        let cancelled = Task { @MainActor in
            withUnsafeCurrentTask { $0?.cancel() }
            await store.refreshOverview()
        }
        await cancelled.value
        XCTAssertNil(store.errorBanner)

        for code in ["token_revoked", "session_expired"] {
            await client.setOverviewError(nil)
            await store.refreshOverview()
            XCTAssertFalse(store.connections.isEmpty, code)
            await client.setOverviewError(DomainError.serverRefused(code: code, message: ""))
            await store.refreshOverview()
            XCTAssertTrue(store.connections.isEmpty, code)
            XCTAssertNotNil(store.errorBanner, code)
        }
    }

    @MainActor
    func testWebHandoffNeverTreatsRawRefreshTapAsVerifiedAuth() async {
        let client = MockPersonalDeviceClient()
        await client.setWebHandoffResult(.ownerHostGuidance(capability: .available, webSessionId: "ws-1"))
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: StubBiometricAuth()
        )

        await store.refreshOverview()
        await store.refreshWebHandoffStatus(sessionId: "ws-1")

        XCTAssertEqual(store.webHandoffStatus.state, .ownerHostRequired)
        XCTAssertFalse(store.webHandoffStatus.state.isServerVerifiedActive)
        XCTAssertTrue(store.webHandoffStatus.guidanceKo.contains("소유자 데스크톱"))
    }

    @MainActor
    func testWebHandoffCapabilityGatesFetchAndStatus() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let boundary = PersonalDeviceBoundaryKey(
            profileId: fixture.host.id,
            environmentId: fixture.host.environmentId,
            baseURL: fixture.host.baseURL.absoluteString,
            scope: .standard,
            pairedGeneration: 0,
            requiresRepair: false
        )
        let store = PersonalDeviceStore(
            boundary: boundary,
            client: fixture.personal,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: StubBiometricAuth()
        )
        let disabledCases: [(snapshotJSON: String, expectedSchemaVerified: Bool, expectedCapability: PersonalCapabilityState)] = [
            (#"{"capabilities":{"schema":1,"items":{"personal_assist.web_handoff":{"state":"unavailable","reason":"disabled"}}}}"#, true, .unavailable),
            (#"{"capabilities":{"schema":1,"items":{}}}"#, true, .unavailable),
            (#"{"capabilities":{"schema":2,"items":{"personal_assist.web_handoff":{"state":"available"}}}}"#, false, .unverified)
        ]

        for testCase in disabledCases {
            let snapshotJSON = testCase.snapshotJSON
            Wave3StubURLProtocol.install { req, _ in
                switch req.url?.path {
                case "/api/snapshot":
                    return (200, Data(snapshotJSON.utf8))
                case "/api/connectors":
                    return (200, Data(#"{"connectors":[]}"#.utf8))
                case "/api/personal-connections/device/pending":
                    return (200, Data(#"{"deviceId":"dev-1","requests":[]}"#.utf8))
                default:
                    return (403, Data(#"{"error":{"code":"owner_required","message":"Local owner required"}}"#.utf8))
                }
            }

            await store.refreshOverview(webSessionId: "ws-1")
            await store.refreshWebHandoffStatus(sessionId: "ws-1")

            XCTAssertEqual(store.capabilities.schemaVerified, testCase.expectedSchemaVerified)
            XCTAssertEqual(store.capabilities.webHandoff, testCase.expectedCapability)
            XCTAssertEqual(store.webHandoffStatus.state, .unavailable)
            XCTAssertFalse(store.webHandoffStatus.state.isServerVerifiedActive)
            XCTAssertTrue(
                Wave3StubURLProtocol.requests.filter { $0.path.hasPrefix("/api/personal-connections/handoff/") }.isEmpty
            )
        }

        let directDisabled = try await fixture.personal.fetchWebHandoffStatus(sessionId: "ws-1", capability: .unavailable)
        let directUnverified = try await fixture.personal.fetchWebHandoffStatus(sessionId: "ws-1", capability: .unverified)
        XCTAssertEqual(directDisabled.state, .unavailable)
        XCTAssertEqual(directUnverified.state, .unavailable)
        XCTAssertTrue(
            Wave3StubURLProtocol.requests.filter { $0.path.hasPrefix("/api/personal-connections/handoff/") }.isEmpty
        )

        let enabledSnapshot = #"{"capabilities":{"schema":1,"items":{"personal_assist.web_handoff":{"state":"available"}}}}"#
        Wave3StubURLProtocol.install { req, _ in
            switch req.url?.path {
            case "/api/snapshot":
                return (200, Data(enabledSnapshot.utf8))
            case "/api/connectors":
                return (200, Data(#"{"connectors":[]}"#.utf8))
            case "/api/personal-connections/device/pending":
                return (200, Data(#"{"deviceId":"dev-1","requests":[]}"#.utf8))
            case "/api/personal-connections/handoff/sessions/ws-1":
                return (403, Data(#"{"error":{"code":"owner_required","message":"Local owner required"}}"#.utf8))
            default:
                return (404, Data(#"{"error":{"code":"not_found","message":"Unexpected"}}"#.utf8))
            }
        }

        await store.refreshOverview(webSessionId: "ws-1")
        XCTAssertTrue(store.capabilities.schemaVerified)
        XCTAssertEqual(store.capabilities.webHandoff, .available)
        XCTAssertEqual(store.webHandoffStatus.state, .ownerHostRequired)
        XCTAssertTrue(store.webHandoffStatus.guidanceKo.contains("소유자 데스크톱"))
        XCTAssertEqual(
            Wave3StubURLProtocol.requests.filter { $0.path == "/api/personal-connections/handoff/sessions/ws-1" }.count,
            1
        )

        await store.refreshWebHandoffStatus(sessionId: "ws-1")
        XCTAssertEqual(store.webHandoffStatus.state, .ownerHostRequired)
        XCTAssertEqual(
            Wave3StubURLProtocol.requests.filter { $0.path == "/api/personal-connections/handoff/sessions/ws-1" }.count,
            2
        )

        let disabledAgainSnapshot = #"{"capabilities":{"schema":1,"items":{"personal_assist.web_handoff":{"state":"unavailable","reason":"disabled"}}}}"#
        Wave3StubURLProtocol.install { req, _ in
            switch req.url?.path {
            case "/api/snapshot":
                return (200, Data(disabledAgainSnapshot.utf8))
            case "/api/connectors":
                return (200, Data(#"{"connectors":[]}"#.utf8))
            case "/api/personal-connections/device/pending":
                return (200, Data(#"{"deviceId":"dev-1","requests":[]}"#.utf8))
            default:
                return (403, Data(#"{"error":{"code":"owner_required","message":"Local owner required"}}"#.utf8))
            }
        }

        await store.refreshOverview(webSessionId: "ws-1")
        XCTAssertEqual(store.capabilities.webHandoff, .unavailable)
        XCTAssertEqual(store.webHandoffStatus.state, .unavailable)
        XCTAssertTrue(
            Wave3StubURLProtocol.requests.filter { $0.path.hasPrefix("/api/personal-connections/handoff/") }.isEmpty
        )
    }

    func testServerWireActionJsonDecodesPendingApprovalAndAllPreviewFields() throws {
        let mailJson = """
        {
          "actionId": "act-wire-1",
          "approvalId": "appr-wire-1",
          "owner": "owner-1",
          "deviceScope": "any_standard_mobile",
          "botId": "bot-1",
          "conversationId": "conv-1",
          "connectionId": "conn-1",
          "connectorId": "gmail",
          "serviceKind": "gmail",
          "accountId": "owner@example.com",
          "actionKind": "mail.send",
          "state": "pending_approval",
          "canonicalPayloadSha256": "sha-1",
          "effectFingerprint": "fp-1",
          "effectId": "eff-1",
          "permissionVersion": 3,
          "policyEpoch": 2,
          "expiresAt": 1899999999000,
          "confirmRepeat": true,
          "targetRef": "gmail:rcpt:hash",
          "preview": {
            "to": ["alice@example.com"],
            "subject": "회의 안내",
            "body": "오후 3시에 진행합니다."
          },
          "createdAt": 1800000000000,
          "updatedAt": 1800000000000
        }
        """
        let decoded = try LivePersonalDeviceClient.decodeActionRecord(from: Data(mailJson.utf8))
        XCTAssertEqual(decoded.state, .pendingApproval)
        XCTAssertTrue(decoded.state.isActionable)
        XCTAssertTrue(decoded.confirmRepeat)
        XCTAssertTrue(decoded.previewSummaryLines.contains("body: 오후 3시에 진행합니다."))
        XCTAssertEqual(PersonalActionState(wire: "claimed"), .claimed)
        XCTAssertEqual(PersonalActionState(wire: "failed_confirmed"), .failedConfirmed)
        XCTAssertEqual(PersonalActionState(wire: "outcome_uncertain"), .outcomeUncertain)
        XCTAssertTrue(PersonalActionState.claimed.isTerminalOrResolved)
        XCTAssertTrue(PersonalActionState.failedConfirmed.isTerminalOrResolved)
        XCTAssertTrue(PersonalActionState.outcomeUncertain.isTerminalOrResolved)
    }

    @MainActor
    func testActionApprovalSuccessPathWithInactiveFaceIdTransitionAndBackgroundDiscard() async {
        let client = MockPersonalDeviceClient()
        let listItemWithoutPreview = makeAction(
            id: "act-approve-ok",
            state: .pendingApproval,
            previewSummaryLines: []
        )
        let fullDetail = makeAction(
            id: "act-approve-ok",
            state: .pendingApproval,
            previewSummaryLines: ["to: alice@example.com", "subject: 확인", "body: 승인 본문"]
        )
        await client.setAction(fullDetail)
        let bio = StubBiometricAuth(result: .success(()))
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: bio
        )
        bio.onAuthenticate = {
            await MainActor.run {
                store.observeScenePhase(.inactive)
            }
        }

        await store.openActionReview(listItemWithoutPreview)
        XCTAssertEqual(store.reviewingAction?.previewSummaryLines.count, 3)

        await store.confirmActionApproval(store.reviewingAction ?? fullDetail)
        let approveCalls = await client.approveCallCount
        XCTAssertEqual(approveCalls, 1)
        XCTAssertEqual(store.actions.first?.state, .approved)

        let secondAction = makeAction(id: "act-bg-cancel", state: .pendingApproval)
        await client.setAction(secondAction)
        store.observeScenePhase(.active)
        bio.onAuthenticate = {
            await MainActor.run {
                store.observeScenePhase(.background)
            }
        }
        await store.openActionReview(secondAction)
        await store.confirmActionApproval(secondAction)
        let approveCallsAfterBg = await client.approveCallCount
        XCTAssertEqual(approveCallsAfterBg, 1)
        XCTAssertNil(store.reviewingAction)
    }

    @MainActor
    func testLateOverviewResponseDoesNotOverwriteNewerApprovedAction() async {
        let client = MockPersonalDeviceClient()
        let pending = makeAction(id: "act-race", state: .pendingApproval)
        await client.setAction(pending)
        await client.setOverview(PersonalOverviewPayload(
            capabilities: PersonalCapabilitiesSnapshot(
                schemaVerified: true,
                connectorRead: .available,
                webRead: .available,
                webHandoff: .available,
                deviceQuery: .available,
                assistAction: .available
            ),
            connections: [],
            pendingQueries: [],
            actions: [pending],
            webHandoffStatus: .ownerHostGuidance(capability: .available),
            deviceId: "dev-ios-1"
        ))
        await client.setOverviewDelayNs(150_000_000)

        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: StubBiometricAuth(result: .success(()))
        )

        let slowOverviewTask = Task { await store.refreshOverview() }
        try? await Task.sleep(nanoseconds: 20_000_000)
        await store.confirmActionApproval(pending)
        XCTAssertEqual(store.actions.first?.state, .approved)

        await slowOverviewTask.value
        XCTAssertEqual(store.actions.first?.state, .approved)
        XCTAssertFalse(store.isLoading)
    }

    @MainActor
    func testExpiredRequestDuringOverviewRefreshDoesNotStrandBusyFlags() async {
        let client = MockPersonalDeviceClient()
        await client.setOverviewDelayNs(80_000_000)
        let store = PersonalDeviceStore(
            boundary: makeStandardBoundary(),
            client: client,
            calendarProvider: StubCalendarBusyProvider(),
            biometrics: StubBiometricAuth()
        )
        let overviewTask = Task { await store.refreshOverview() }
        try? await Task.sleep(nanoseconds: 10_000_000)
        store.prepareCalendarConsent(for: makeCalendarRequest(id: "req-exp", expiresAt: Date().addingTimeInterval(-5)))
        await overviewTask.value
        XCTAssertFalse(store.isLoading)
        XCTAssertFalse(store.isSubmittingQuery)
        XCTAssertNil(store.busyActionId)
    }
}
