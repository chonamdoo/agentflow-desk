@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private func makeSampleAction(
    actionId: String = "act_1",
    approvalId: String? = "apr_1",
    state: PersonalActionState = .pendingApproval,
    rawState: String = "pending_approval",
    approvedAtMs: Int64? = 1766318000000,
    expiresAtMs: Int64 = 4102444800000,
    effectId: String = "eff_1",
    sha256: String = "abc123",
    permissionVersion: Int64 = 3
) -> PersonalActionRecord {
    PersonalActionRecord(
        actionId: actionId,
        approvalId: approvalId,
        owner: "owner-1",
        deviceScope: "owner_devices",
        botId: "bot-1",
        conversationId: "conv-1",
        connectionId: "conn-1",
        connectorId: "gmail",
        serviceKind: "mail",
        accountId: "acct-1",
        actionKind: .mailSend,
        rawActionKind: "mail.send",
        state: state,
        rawState: rawState,
        canonicalPayloadSha256: sha256,
        effectFingerprint: "fp_1",
        effectId: effectId,
        permissionVersion: permissionVersion,
        policyEpoch: 1,
        expiresAtMs: expiresAtMs,
        confirmRepeat: false,
        targetRef: "alice@example.com",
        previewSummaryLines: ["subject: Hello"],
        approvedAtMs: approvedAtMs,
        approvedBy: approvedAtMs != nil ? "mobile:standard:dev1" : nil,
        approvedDevice: approvedAtMs != nil ? "dev1" : nil,
        completedAtMs: nil,
        outcomeCode: nil,
        externalRef: nil,
        createdAtMs: 1766317000000,
        updatedAtMs: 1766318000000
    )
}

private func makeActionSummaryJSON(
    actionId: String = "act_1",
    effectId: String = "eff_1",
    state: String = "outcome_uncertain",
    outcomeCode: String = "dispatch_timeout"
) -> String {
    """
    {
      "actionId": "\(actionId)",
      "approvalId": "apr_1",
      "owner": "owner-1",
      "deviceScope": "owner_devices",
      "botId": "bot-1",
      "conversationId": "conv-1",
      "connectionId": "conn-1",
      "connectorId": "gmail",
      "serviceKind": "mail",
      "accountId": "acct-1",
      "actionKind": "mail.send",
      "state": "\(state)",
      "canonicalPayloadSha256": "abc123",
      "effectFingerprint": "fp_1",
      "effectId": "\(effectId)",
      "permissionVersion": 3,
      "policyEpoch": 1,
      "expiresAt": 4102444800000,
      "confirmRepeat": false,
      "targetRef": "alice@example.com",
      "preview": { "subject": "Hello" },
      "approvedAt": 1766318000000,
      "approvedBy": "mobile:standard:dev1",
      "approvedDevice": "dev1",
      "claimedAt": 1766318001000,
      "dispatchAttemptedAt": 1766318002000,
      "completedAt": null,
      "outcomeCode": "\(outcomeCode)",
      "externalRef": null,
      "externalLink": null,
      "confirmedStart": null,
      "confirmedEnd": null,
      "createdAt": 1766317000000,
      "updatedAt": 1766318003000
    }
    """
}

final class PersonalActionExecutionTests: XCTestCase {
    func testDecodes502OutcomeUncertainWithoutDroppingResultObject() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let actionJSON = makeActionSummaryJSON(state: "outcome_uncertain", outcomeCode: "upstream_502")
        let body = """
        {
          "ok": false,
          "reconcileRequired": true,
          "state": "outcome_uncertain",
          "actionId": "act_1",
          "effectId": "eff_1",
          "externalRef": null,
          "externalLink": null,
          "confirmedStart": null,
          "confirmedEnd": null,
          "outcomeCode": "upstream_502",
          "action": \(actionJSON)
        }
        """
        Wave3StubURLProtocol.install { _, _ in (502, Data(body.utf8)) }
        let outcome = try await fixture.personal.executePersonalAction(makeSampleAction())
        XCTAssertEqual(outcome.httpStatus, 502)
        XCTAssertFalse(outcome.ok)
        XCTAssertTrue(outcome.reconcileRequired)
        XCTAssertEqual(outcome.state, .outcomeUncertain)
        XCTAssertEqual(outcome.outcomeCode, "upstream_502")
        XCTAssertEqual(Wave3StubURLProtocol.requests.last?.path, "/api/personal-connections/actions/act_1/execute")
    }

    func testBlocksExpiredOrUnapprovedActionLocally() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        Wave3StubURLProtocol.install { _, _ in (200, Data("{}".utf8)) }
        do {
            _ = try await fixture.personal.executePersonalAction(makeSampleAction(approvedAtMs: nil))
            XCTFail("Expected unapproved rejection")
        } catch is DomainError {
        }
        do {
            _ = try await fixture.personal.executePersonalAction(makeSampleAction(expiresAtMs: 1000))
            XCTFail("Expected expired rejection")
        } catch is DomainError {
        }
        XCTAssertTrue(Wave3StubURLProtocol.requests.isEmpty)
    }

    func testRequiresOkAndReconcileRequiredFieldsFailClosed() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let actionJSON = makeActionSummaryJSON(state: "succeeded", outcomeCode: "ok")
        let incomplete = """
        {
          "state": "succeeded",
          "actionId": "act_1",
          "effectId": "eff_1",
          "action": \(actionJSON)
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(incomplete.utf8)) }
        do {
            _ = try await fixture.personal.executePersonalAction(makeSampleAction())
            XCTFail("Expected missing ok/reconcileRequired failure")
        } catch is DomainError {
        }
    }
}

final class PersonalActionReconcileTests: XCTestCase {
    func testDecodes503InconclusiveResultAndSendsEmptyObjectWhenNoProviderId() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let actionJSON = makeActionSummaryJSON(state: "outcome_uncertain", outcomeCode: "reconcile_inconclusive")
        let body = """
        {
          "reconciled": false,
          "state": "outcome_uncertain",
          "actionId": "act_1",
          "effectId": "eff_1",
          "externalRef": null,
          "externalLink": null,
          "confirmedStart": null,
          "confirmedEnd": null,
          "outcomeCode": "reconcile_inconclusive",
          "action": \(actionJSON)
        }
        """
        Wave3StubURLProtocol.install { _, _ in (503, Data(body.utf8)) }
        let outcome = try await fixture.personal.reconcilePersonalAction(actionId: "act_1", providerResultId: nil)
        XCTAssertEqual(outcome.httpStatus, 503)
        XCTAssertFalse(outcome.reconciled)
        XCTAssertEqual(outcome.state, .outcomeUncertain)
        XCTAssertEqual(Wave3StubURLProtocol.requests.last?.body, "{}")
    }

    func testDecodes200ResolvedFailureAndValidatesProviderResultId() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let actionJSON = makeActionSummaryJSON(state: "failed_confirmed", outcomeCode: "provider_rejected")
        let body = """
        {
          "reconciled": true,
          "state": "failed_confirmed",
          "actionId": "act_1",
          "effectId": "eff_1",
          "externalRef": "prov:123",
          "externalLink": null,
          "confirmedStart": null,
          "confirmedEnd": null,
          "outcomeCode": "provider_rejected",
          "action": \(actionJSON)
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(body.utf8)) }
        let outcome = try await fixture.personal.reconcilePersonalAction(actionId: "act_1", providerResultId: "prov:123")
        XCTAssertTrue(outcome.reconciled)
        XCTAssertEqual(outcome.state, .failedConfirmed)
        XCTAssertTrue(Wave3StubURLProtocol.requests.last?.body.contains("prov:123") == true)

        do {
            _ = try await fixture.personal.reconcilePersonalAction(actionId: "act_1", providerResultId: "bad id!")
            XCTFail("Expected invalid providerResultId failure")
        } catch is DomainError {
        }
    }
}

final class Wave3PermissionTests: XCTestCase {
    func testCapabilityAndScopeMatrixFailClosed() {
        let verifiedAvailable = PersonalCapabilitiesSnapshot(
            schemaVerified: true,
            connectorRead: .unavailable,
            webRead: .unavailable,
            webHandoff: .unavailable,
            deviceQuery: .unavailable,
            assistAction: .available
        )
        let unverified = PersonalCapabilitiesSnapshot.unverified
        let action = makeSampleAction()
        let uncertain = makeSampleAction(state: .outcomeUncertain, rawState: "outcome_uncertain")

        XCTAssertTrue(Wave3ParityPolicy.canExecutePersonalAction(scope: .standard, capabilities: verifiedAvailable, action: action, now: Date(timeIntervalSince1970: 1766318500)))
        XCTAssertFalse(Wave3ParityPolicy.canExecutePersonalAction(scope: .readonly, capabilities: verifiedAvailable, action: action, now: Date(timeIntervalSince1970: 1766318500)))
        XCTAssertFalse(Wave3ParityPolicy.canExecutePersonalAction(scope: nil, capabilities: verifiedAvailable, action: action, now: Date(timeIntervalSince1970: 1766318500)))
        XCTAssertFalse(Wave3ParityPolicy.canExecutePersonalAction(scope: .standard, capabilities: unverified, action: action, now: Date(timeIntervalSince1970: 1766318500)))
        XCTAssertFalse(Wave3ParityPolicy.canExecutePersonalAction(scope: .standard, capabilities: verifiedAvailable, action: action, estopActive: true, now: Date(timeIntervalSince1970: 1766318500)))
        XCTAssertTrue(Wave3ParityPolicy.canReconcilePersonalAction(scope: .standard, capabilities: verifiedAvailable, action: uncertain))
        XCTAssertFalse(Wave3ParityPolicy.canReconcilePersonalAction(scope: .standard, capabilities: unverified, action: uncertain))
        XCTAssertFalse(Wave3ParityPolicy.canSaveUsageSettings(scope: .readonly))
        XCTAssertTrue(Wave3ParityPolicy.canSaveUsageSettings(scope: .standard))
        XCTAssertFalse(Wave3ParityPolicy.canArchiveSession(scope: .readonly))
        XCTAssertTrue(Wave3ParityPolicy.canArchiveSession(scope: .standard))
        XCTAssertTrue(Wave3ParityPolicy.canSignOut(hasActiveProfile: true))
        XCTAssertFalse(Wave3ParityPolicy.canSignOut(hasActiveProfile: false))
    }

    func testReadOnlyHostRejectsWriteMethodsBeforeSendingNetworkRequest() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        Wave3StubURLProtocol.install { _, _ in (200, Data("{}".utf8)) }
        do {
            _ = try await fixture.client.saveUsageSettings(UsagePreferencesPayload(timezone: "UTC"))
            XCTFail("Expected mobile_readonly refusal")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        do {
            _ = try await fixture.client.archiveSession(id: "s1")
            XCTFail("Expected mobile_readonly refusal")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "mobile_readonly")
        }
        do {
            _ = try await fixture.personal.executePersonalAction(makeSampleAction())
            XCTFail("Expected readonly refusal")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "readonly_device_forbidden")
        }
        XCTAssertTrue(Wave3StubURLProtocol.requests.isEmpty)
    }

    func testHostSwitchInvalidatesBoundClient() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard, hostId: "host-a")
        let hostB = RemoteHostProfile(
            id: "host-b",
            label: "Host B",
            baseURL: try XCTUnwrap(URL(string: "https://desk-b.tail.ts.net")),
            scope: .standard
        )
        try await fixture.store.saveProfile(hostB, bearerToken: "tok_b")
        _ = try await fixture.store.selectProfile(id: "host-b")
        Wave3StubURLProtocol.install { _, _ in (200, Data("{\"pairings\":[],\"pending\":[]}".utf8)) }
        do {
            _ = try await fixture.client.fetchChannelPairings()
            XCTFail("Expected host switch invalidation")
        } catch DomainError.noActiveProfile {
        }
        XCTAssertTrue(Wave3StubURLProtocol.requests.isEmpty)
    }

    @MainActor
    func testPersonalDeviceStoreBlocksExecuteAndReconcileDuringEstop() async throws {
        struct NoopCalendarProvider: PersonalCalendarBusyProviding {
            func authorizationState() -> PersonalCalendarAuthorizationState { .notDetermined }
            func requestAccess() async -> PersonalCalendarAuthorizationState { .denied }
            func availableCalendars() -> [PersonalCalendarDescriptor] { [] }
            func fetchBusyIntervals(calendarIds: Set<String>, scope: PersonalCalendarBusyScope) throws -> [PersonalBusyInterval] { [] }
        }
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard, hostId: "host-estop")
        let action = makeSampleAction()
        let uncertain = makeSampleAction(state: .outcomeUncertain, rawState: "outcome_uncertain")
        let snapshotJSON = """
        {
          "capabilities": {
            "schema": 1,
            "items": {
              "personal_assist.action": { "state": "available" }
            }
          }
        }
        """
        let actionsJSON = "{\"actions\":[\(makeActionSummaryJSON(state: "pending_approval", outcomeCode: "approved")),\(makeActionSummaryJSON(actionId: "act_2", effectId: "eff_2", state: "outcome_uncertain", outcomeCode: "dispatch_timeout"))]}"
        Wave3StubURLProtocol.install { req, _ in
            if req.url?.path == "/api/snapshot" { return (200, Data(snapshotJSON.utf8)) }
            if req.url?.path == "/api/connectors" { return (200, Data("{\"connectors\":[]}".utf8)) }
            if req.url?.path == "/api/personal-connections/actions" { return (200, Data(actionsJSON.utf8)) }
            return (500, Data("{\"error\":{\"code\":\"unexpected\"}}".utf8))
        }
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
            calendarProvider: NoopCalendarProvider(),
            estopActive: false,
            now: { Date(timeIntervalSince1970: 1766318500) }
        )
        await store.refreshOverview()
        XCTAssertTrue(store.actionsSlice.canExecute)
        XCTAssertTrue(store.canExecuteAction(action))
        XCTAssertTrue(store.canReconcileAction(uncertain))

        store.observeEstop(true)
        XCTAssertFalse(store.actionsSlice.canExecute)
        XCTAssertFalse(store.canExecuteAction(action))
        XCTAssertFalse(store.canReconcileAction(uncertain))

        let requestCountBefore = Wave3StubURLProtocol.requests.count
        await store.executeAction(action)
        await store.reconcileAction(uncertain, providerResultId: nil)
        XCTAssertEqual(Wave3StubURLProtocol.requests.count, requestCountBefore)
        XCTAssertNotNil(store.errorBanner)
    }
}
