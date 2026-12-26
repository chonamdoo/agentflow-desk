@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import Foundation
import SwiftUI
import XCTest

#if os(macOS)
private final class RealServerStubCalendarProvider: PersonalCalendarBusyProviding, @unchecked Sendable {
    var authState: PersonalCalendarAuthorizationState = .fullAccess
    var calendars: [PersonalCalendarDescriptor] = [
        PersonalCalendarDescriptor(id: "cal-synth-1", title: "합성 업무 캘린더", sourceTitle: "Test")
    ]
    var intervals: [PersonalBusyInterval] = []

    func authorizationState() -> PersonalCalendarAuthorizationState { authState }
    func requestAccess() async -> PersonalCalendarAuthorizationState { authState }
    func availableCalendars() -> [PersonalCalendarDescriptor] {
        authState.canReadBusyIntervals ? calendars : []
    }
    func fetchBusyIntervals(
        calendarIds: Set<String>,
        scope: PersonalCalendarBusyScope
    ) throws -> [PersonalBusyInterval] {
        guard authState.canReadBusyIntervals else {
            throw DomainError.serverRefused(code: "calendar_denied", message: authState.guidanceKo)
        }
        return intervals
    }
}

private final class RealServerStubBiometrics: BiometricAuthenticator, @unchecked Sendable {
    var callCount = 0
    func authenticate(reason: String) async -> Result<Void, DomainError> {
        callCount += 1
        return .success(())
    }
}

final class PersonalDeviceRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func requestRaw(
        method: String,
        url: URL,
        token: String?,
        bodyData: Data?
    ) async throws -> (Int, Data) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let bodyData {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = bodyData
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        return (status, data)
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        let data = try body.map { try JSONSerialization.data(withJSONObject: $0) }
        let (status, responseData) = try await requestRaw(
            method: method,
            url: url,
            token: token,
            bodyData: data
        )
        let obj = (try? JSONSerialization.jsonObject(with: responseData) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private struct Desk: Sendable {
        let baseURL: URL
        let token: String

        init(_ server: RealAfDeskServerHandle) {
            baseURL = server.baseURL
            token = server.token
        }
    }

    private static func pairDevice(
        server: Desk,
        scope: String,
        name: String
    ) async throws -> (token: String, sessionId: String) {
        let (pairStatus, pairBody) = try await requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
            token: server.token,
            body: ["allowLoopback": true, "scope": scope]
        )
        XCTAssertEqual(pairStatus, 200, "mobile-pair failed: \(pairBody)")
        let pairCode = try XCTUnwrap(pairBody["code"] as? String)
        let (exStatus, exBody) = try await requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
            token: nil,
            body: [
                "code": pairCode,
                "scope": scope,
                "deviceName": name,
                "platform": "ios"
            ]
        )
        XCTAssertEqual(exStatus, 200, "pair/exchange failed: \(exBody)")
        let token = try XCTUnwrap(exBody["sessionToken"] as? String)
        let sessionId = try XCTUnwrap(
            (exBody["sessionId"] as? String)
                ?? (exBody["deviceId"] as? String)
                ?? ((exBody["device"] as? [String: Any])?["id"] as? String)
        )
        return (token, sessionId)
    }

    @MainActor
    func testPersonalDeviceQueryConsentRevocationReadOnlyAndHandoffAgainstRealServer() async throws {
        guard let rawServerBin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let migrationsDir = repoRootFromTestFile()
            .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: migrationsDir
        )
        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)

            let (stdToken, stdDeviceId) = try await Self.pairDevice(
                server: Desk(server),
                scope: "mobile:standard",
                name: "iOS Standard Device A"
            )
            let (roToken, _) = try await Self.pairDevice(
                server: Desk(server),
                scope: "mobile:readonly",
                name: "iOS ReadOnly Device"
            )

            let stdTokenStore = RealServerTokenStore()
            let stdProfileStore = RemoteProfileStore(tokenStore: stdTokenStore)
            let stdProfile = RemoteHostProfile(
                id: server.baseURL.absoluteString,
                label: "RealServerStd",
                baseURL: server.baseURL,
                scope: .standard
            )
            try await stdProfileStore.saveProfile(stdProfile, bearerToken: stdToken)
            _ = try await stdProfileStore.selectProfile(id: stdProfile.id)
            let stdClient = LivePersonalDeviceClient(
                api: AgentFlowAPIClient(),
                profileStore: stdProfileStore,
                boundHost: stdProfile
            )

            let roTokenStore = RealServerTokenStore()
            let roProfileStore = RemoteProfileStore(tokenStore: roTokenStore)
            let roProfile = RemoteHostProfile(
                id: server.baseURL.absoluteString,
                label: "RealServerRO",
                baseURL: server.baseURL,
                scope: .readonly
            )
            try await roProfileStore.saveProfile(roProfile, bearerToken: roToken)
            _ = try await roProfileStore.selectProfile(id: roProfile.id)
            let roClient = LivePersonalDeviceClient(
                api: AgentFlowAPIClient(),
                profileStore: roProfileStore,
                boundHost: roProfile
            )

            let (roPresenceStatus, _) = try await Self.requestJSON(
                method: "PUT",
                url: server.baseURL.appendingPathComponent("/api/personal-connections/device-presence"),
                token: roToken,
                body: ["online": true, "supportedKinds": ["calendar_busy"], "ttlSecs": 60]
            )
            XCTAssertEqual(roPresenceStatus, 403)

            let (roActionsStatus, _) = try await Self.requestJSON(
                method: "GET",
                url: server.baseURL.appendingPathComponent("/api/personal-connections/actions"),
                token: roToken,
                body: nil
            )
            XCTAssertEqual(roActionsStatus, 403)

            let roStore = PersonalDeviceStore(
                boundary: PersonalDeviceBoundaryKey(
                    profileId: roProfile.id,
                    environmentId: nil,
                    baseURL: roProfile.baseURL.absoluteString,
                    scope: .readonly,
                    pairedGeneration: 1,
                    requiresRepair: false
                ),
                client: roClient,
                calendarProvider: RealServerStubCalendarProvider(),
                biometrics: RealServerStubBiometrics()
            )
            await roStore.refreshOverview()
            await roStore.setPresenceOnline(true)
            XCTAssertFalse(roStore.isPresenceOnline)
            XCTAssertTrue(roStore.pendingQueries.isEmpty)
            XCTAssertTrue(roStore.actions.isEmpty)

            let (botStatus, botBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: [
                    "displayName": "PA18 Personal Assistant",
                    "role": "Personal Assistant",
                    "kind": "assistant",
                    "autonomyLevel": 1
                ]
            )
            XCTAssertLessThan(botStatus, 300, "create bot failed: \(botBody)")
            let botId = try XCTUnwrap(
                ((botBody["bot"] as? [String: Any])?["botId"] as? String)
                    ?? (botBody["botId"] as? String)
            )
            let convId = "conv-\(botId)"

            let (permCalStatus, permCalBody) = try await Self.requestJSON(
                method: "PUT",
                url: server.baseURL.appendingPathComponent("/api/personal-connections/device-permission"),
                token: server.token,
                body: [
                    "deviceId": stdDeviceId,
                    "botId": botId,
                    "conversationId": convId,
                    "queryKind": "calendar_busy",
                    "allow": true
                ]
            )
            XCTAssertEqual(permCalStatus, 200, "device-permission calendar failed: \(permCalBody)")

            let (permContactStatus, permContactBody) = try await Self.requestJSON(
                method: "PUT",
                url: server.baseURL.appendingPathComponent("/api/personal-connections/device-permission"),
                token: server.token,
                body: [
                    "deviceId": stdDeviceId,
                    "botId": botId,
                    "conversationId": convId,
                    "queryKind": "contact_selected",
                    "allow": true
                ]
            )
            XCTAssertEqual(permContactStatus, 200, "device-permission contact failed: \(permContactBody)")

            let calProvider = RealServerStubCalendarProvider()
            let iso = ISO8601DateFormatter()
            iso.formatOptions = [.withInternetDateTime]
            let busyStart = try XCTUnwrap(iso.date(from: "2026-12-20T01:00:00Z"))
            let busyEnd = try XCTUnwrap(iso.date(from: "2026-12-20T02:00:00Z"))
            calProvider.intervals = [try XCTUnwrap(PersonalBusyInterval(start: busyStart, end: busyEnd))]

            let stdStore = PersonalDeviceStore(
                boundary: PersonalDeviceBoundaryKey(
                    profileId: stdProfile.id,
                    environmentId: nil,
                    baseURL: stdProfile.baseURL.absoluteString,
                    scope: .standard,
                    pairedGeneration: 1,
                    requiresRepair: false
                ),
                client: stdClient,
                calendarProvider: calProvider,
                biometrics: RealServerStubBiometrics()
            )
            await stdStore.setPresenceOnline(true, ttlSecs: 60)
            XCTAssertTrue(stdStore.isPresenceOnline)

            let calQueryBodyData = try JSONSerialization.data(withJSONObject: [
                "requestId": "req-ios-cal-1",
                "deviceId": stdDeviceId,
                "botId": botId,
                "conversationId": convId,
                "queryKind": "calendar_busy",
                "scope": [
                    "timeZone": "Asia/Seoul",
                    "start": "2026-12-20T09:00:00+09:00",
                    "end": "2026-12-20T18:00:00+09:00"
                ],
                "timeoutMs": 15000
            ])
            let calQueryURL = server.baseURL.appendingPathComponent("/api/personal-connections/device/query")
            let ownerToken = server.token
            let calQueryTask = Task<(Int, Data), Error> {
                try await Self.requestRaw(
                    method: "POST",
                    url: calQueryURL,
                    token: ownerToken,
                    bodyData: calQueryBodyData
                )
            }

            var pendingCal: PersonalDevicePendingRequest?
            for _ in 0..<40 {
                await stdStore.refreshOverview()
                if let found = stdStore.pendingQueries.first(where: { $0.requestId == "req-ios-cal-1" }) {
                    pendingCal = found
                    break
                }
                try await Task.sleep(nanoseconds: 50_000_000)
            }
            let calRequest = try XCTUnwrap(pendingCal)
            stdStore.prepareCalendarConsent(for: calRequest)
            XCTAssertEqual(stdStore.activeConsentPreview?.busyIntervalCount, 1)
            await stdStore.confirmConsentAndSend()

            let (calQueryStatus, calQueryData) = try await calQueryTask.value
            let calQueryBody = (try? JSONSerialization.jsonObject(with: calQueryData) as? [String: Any]) ?? [:]
            XCTAssertEqual(calQueryStatus, 200, "calendar query failed: \(calQueryBody)")
            XCTAssertEqual(calQueryBody["status"] as? String, "accepted")
            let calResult = try XCTUnwrap(calQueryBody["result"] as? [String: Any])
            let busyList = try XCTUnwrap(calResult["busy"] as? [[String: Any]])
            XCTAssertEqual(busyList.count, 1)
            XCTAssertEqual(Set(busyList[0].keys), Set(["start", "end"]))

            let contactQueryBodyData = try JSONSerialization.data(withJSONObject: [
                "requestId": "req-ios-contact-1",
                "deviceId": stdDeviceId,
                "botId": botId,
                "conversationId": convId,
                "queryKind": "contact_selected",
                "scope": [
                    "allowedFields": ["displayName", "phone"]
                ],
                "timeoutMs": 15000
            ])
            let contactQueryTask = Task<(Int, Data), Error> {
                try await Self.requestRaw(
                    method: "POST",
                    url: calQueryURL,
                    token: ownerToken,
                    bodyData: contactQueryBodyData
                )
            }

            var pendingContact: PersonalDevicePendingRequest?
            for _ in 0..<40 {
                await stdStore.refreshOverview()
                if let found = stdStore.pendingQueries.first(where: { $0.requestId == "req-ios-contact-1" }) {
                    pendingContact = found
                    break
                }
                try await Task.sleep(nanoseconds: 50_000_000)
            }
            let contactRequest = try XCTUnwrap(pendingContact)
            let picked = PersonalContactSanitizer.extractAllowedFields(
                from: PersonalRawContactCandidate(
                    displayName: "홍길동",
                    phone: "010-9999-0000",
                    email: "never-sent@example.com",
                    organization: "미전송 조직"
                ),
                allowedFields: [.displayName, .phone]
            )
            stdStore.completeContactSelection(for: contactRequest, outcome: picked)
            XCTAssertEqual(stdStore.activeConsentPreview?.sharedFieldLabels, ["이름", "전화번호"])
            await stdStore.confirmConsentAndSend()

            let (contactQueryStatus, contactQueryData) = try await contactQueryTask.value
            let contactQueryBody = (try? JSONSerialization.jsonObject(with: contactQueryData) as? [String: Any]) ?? [:]
            XCTAssertEqual(contactQueryStatus, 200, "contact query failed: \(contactQueryBody)")
            let contactResult = try XCTUnwrap(contactQueryBody["result"] as? [String: Any])
            let contactObj = try XCTUnwrap(contactResult["contact"] as? [String: String])
            XCTAssertEqual(contactObj, ["displayName": "홍길동", "phone": "010-9999-0000"])
            XCTAssertNil(contactObj["email"])
            XCTAssertNil(contactObj["organization"])

            let revokeQueryBodyData = try JSONSerialization.data(withJSONObject: [
                "requestId": "req-ios-revoke-1",
                "deviceId": stdDeviceId,
                "botId": botId,
                "conversationId": convId,
                "queryKind": "calendar_busy",
                "scope": [
                    "timeZone": "Asia/Seoul",
                    "start": "2026-12-20T09:00:00+09:00",
                    "end": "2026-12-20T18:00:00+09:00"
                ],
                "timeoutMs": 15000
            ])
            let revokeQueryTask = Task<(Int, Data), Error> {
                try await Self.requestRaw(
                    method: "POST",
                    url: calQueryURL,
                    token: ownerToken,
                    bodyData: revokeQueryBodyData
                )
            }

            var pendingRevoke: PersonalDevicePendingRequest?
            for _ in 0..<40 {
                await stdStore.refreshOverview()
                if let found = stdStore.pendingQueries.first(where: { $0.requestId == "req-ios-revoke-1" }) {
                    pendingRevoke = found
                    break
                }
                try await Task.sleep(nanoseconds: 50_000_000)
            }
            let revokeRequest = try XCTUnwrap(pendingRevoke)
            stdStore.prepareCalendarConsent(for: revokeRequest)

            let (revokePermStatus, _) = try await Self.requestJSON(
                method: "PUT",
                url: server.baseURL.appendingPathComponent("/api/personal-connections/device-permission"),
                token: server.token,
                body: [
                    "deviceId": stdDeviceId,
                    "botId": botId,
                    "conversationId": convId,
                    "queryKind": "calendar_busy",
                    "allow": false
                ]
            )
            XCTAssertEqual(revokePermStatus, 200)

            await stdStore.confirmConsentAndSend()
            let (revokeQueryStatus, revokeQueryData) = try await revokeQueryTask.value
            let revokeQueryBody = (try? JSONSerialization.jsonObject(with: revokeQueryData) as? [String: Any]) ?? [:]
            XCTAssertEqual(revokeQueryStatus, 409)
            XCTAssertEqual(revokeQueryBody["status"] as? String, "revoked")
            XCTAssertEqual(stdStore.gate.lastDiscardReason, .permissionRevoked)

            await stdStore.refreshWebHandoffStatus(sessionId: "ws-not-local")
            XCTAssertTrue(stdStore.capabilities.schemaVerified)
            XCTAssertEqual(stdStore.capabilities.webHandoff, .unavailable)
            XCTAssertEqual(stdStore.webHandoffStatus.state, .unavailable)
            XCTAssertFalse(stdStore.webHandoffStatus.state.isServerVerifiedActive)

            let largeFontView = PersonalDeviceHubView(store: stdStore)
                .environment(\.sizeCategory, .accessibilityExtraExtraExtraLarge)
            let host = NSHostingController(rootView: largeFontView)
            host.view.frame = NSRect(x: 0, y: 0, width: 320, height: 844)
            host.view.layoutSubtreeIfNeeded()
            XCTAssertGreaterThanOrEqual(host.view.fittingSize.width, 0)

            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }

    @MainActor
    func testAQuestionArrivesWithoutRefreshingAndIsAnsweredOnceAgainstRealServer() async throws {
        let serverBin = try XCTUnwrap(ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"])
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: serverBin.trimmingCharacters(in: .whitespacesAndNewlines),
            migrationsDir: repoRootFromTestFile().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        do {
            try await followQuestions(on: Desk(server))
            await server.stop()
        } catch {
            await server.stop()
            throw error
        }
    }

    @MainActor
    private func followQuestions(on server: Desk) async throws {
        let connections = server.baseURL.appendingPathComponent("/api/personal-connections")
        let ownerToken = server.token
        let (setupStatus, _) = try await Self.requestJSON(
            method: "POST", url: server.baseURL.appendingPathComponent("/api/setup/complete"), token: ownerToken, body: [:]
        )
        XCTAssertLessThan(setupStatus, 300)
        let (phoneToken, deviceId) = try await Self.pairDevice(server: server, scope: "mobile:standard", name: "Following Phone")
        let (botStatus, botBody) = try await Self.requestJSON(
            method: "POST",
            url: server.baseURL.appendingPathComponent("/api/bots"),
            token: ownerToken,
            body: ["displayName": "일정 봇", "role": "Personal Assistant", "kind": "assistant", "autonomyLevel": 1]
        )
        XCTAssertLessThan(botStatus, 300, "\(botBody)")
        let botId = try XCTUnwrap(((botBody["bot"] as? [String: Any])?["botId"] as? String) ?? (botBody["botId"] as? String))
        let (permissionStatus, _) = try await Self.requestJSON(
            method: "PUT",
            url: connections.appendingPathComponent("device-permission"),
            token: ownerToken,
            body: [
                "deviceId": deviceId, "botId": botId, "conversationId": "conv-\(botId)", "queryKind": "calendar_busy", "allow": true
            ]
        )
        XCTAssertEqual(permissionStatus, 200)

        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(
            id: server.baseURL.absoluteString, label: "FollowingPhone", baseURL: server.baseURL, scope: .standard
        )
        try await profiles.saveProfile(profile, bearerToken: phoneToken)
        _ = try await profiles.selectProfile(id: profile.id)
        let store = PersonalDeviceStore(
            boundary: PersonalDeviceBoundaryKey(
                profileId: profile.id,
                environmentId: nil,
                baseURL: profile.baseURL.absoluteString,
                scope: .standard,
                pairedGeneration: 1,
                requiresRepair: false
            ),
            client: LivePersonalDeviceClient(api: AgentFlowAPIClient(), profileStore: profiles, boundHost: profile),
            calendarProvider: RealServerStubCalendarProvider(),
            biometrics: RealServerStubBiometrics()
        )
        await store.setPresenceOnline(true)
        XCTAssertTrue(store.isPresenceOnline)
        let following = Task { await store.followPendingQueries() }
        defer { following.cancel() }

        try await Task.sleep(for: .seconds(65))
        XCTAssertTrue(store.isReceivingQueries)

        let answered = try askCalendar("follow-1", waiting: 20_000, deviceId: deviceId, botId: botId, url: connections, token: ownerToken)
        let question = try await waitForQuestion("follow-1", in: store)
        store.prepareCalendarConsent(for: question)
        await store.confirmConsentAndSend()
        let (answerStatus, answerBody) = try await answered.value
        XCTAssertEqual(answerStatus, 200, String(decoding: answerBody, as: UTF8.self))
        XCTAssertTrue(store.pendingQueries.isEmpty)

        let (againStatus, againBody) = try await Self.requestJSON(
            method: "POST",
            url: connections.appendingPathComponent("device/respond"),
            token: phoneToken,
            body: [
                "requestId": question.requestId,
                "deviceId": deviceId,
                "permissionVersion": question.permissionVersion,
                "decision": "denied"
            ]
        )
        XCTAssertTrue([404, 409, 410].contains(againStatus), "\(againStatus) \(againBody)")

        let unanswered = try askCalendar("follow-2", waiting: 5_000, deviceId: deviceId, botId: botId, url: connections, token: ownerToken)
        _ = try await waitForQuestion("follow-2", in: store)
        let (lateStatus, _) = try await unanswered.value
        XCTAssertNotEqual(lateStatus, 200)
        for _ in 0..<100 where store.endedQueries.isEmpty { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(store.endedQueries.map(\.requestId), ["follow-2"])
        XCTAssertTrue(store.pendingQueries.isEmpty)

        await store.setPresenceOnline(false)
        await following.value
        XCTAssertFalse(store.isReceivingQueries)
    }

    private func askCalendar(
        _ requestId: String, waiting milliseconds: Int, deviceId: String, botId: String, url: URL, token: String
    ) throws -> Task<(Int, Data), Error> {
        let body = try JSONSerialization.data(withJSONObject: [
            "requestId": requestId,
            "deviceId": deviceId,
            "botId": botId,
            "conversationId": "conv-\(botId)",
            "queryKind": "calendar_busy",
            "scope": ["timeZone": "Asia/Seoul", "start": "2026-12-20T09:00:00+09:00", "end": "2026-12-20T18:00:00+09:00"],
            "timeoutMs": milliseconds
        ])
        return Task {
            try await Self.requestRaw(method: "POST", url: url.appendingPathComponent("device/query"), token: token, bodyData: body)
        }
    }

    @MainActor
    private func waitForQuestion(_ requestId: String, in store: PersonalDeviceStore) async throws -> PersonalDevicePendingRequest {
        for _ in 0..<80 {
            if let found = store.pendingQueries.first(where: { $0.requestId == requestId }) { return found }
            try await Task.sleep(for: .milliseconds(100))
        }
        return try XCTUnwrap(store.pendingQueries.first { $0.requestId == requestId }, "새로고침 없이 질문이 나타나지 않음")
    }
}
#endif
