import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowFeatures

final class UnifiedConnectionsTests: XCTestCase {
    func testThreeTabDefinitionsAndStateTransitions() {
        XCTAssertEqual(UnifiedConnectionsTab.allCases, [.tools, .channels, .externalBots])
        XCTAssertEqual(UnifiedConnectionsTab.allCases.map(\.labelKo), ["도구", "채널", "외부 봇"])

        var state = UnifiedConnectionsState()
        XCTAssertEqual(state.selectedTab, .tools)

        state.selectTab(.channels)
        XCTAssertEqual(state.selectedTab, .channels)

        state.selectTab(.externalBots)
        XCTAssertEqual(state.selectedTab, .externalBots)
    }

    func testMcpBotScopeHonestCopy() {
        let allScope = McpBotScope.resolve(targetBotIds: [])
        XCTAssertEqual(allScope, .allAllowedBots)
        XCTAssertEqual(allScope.labelKo, "모든 허용된 봇")

        let whitespaceOnly = McpBotScope.resolve(targetBotIds: ["", "   "])
        XCTAssertEqual(whitespaceOnly, .allAllowedBots)
        XCTAssertEqual(whitespaceOnly.labelKo, "모든 허용된 봇")

        let selectedScope = McpBotScope.resolve(targetBotIds: ["bot-1", "bot-2"])
        XCTAssertEqual(selectedScope, .selectedBots(count: 2))
        XCTAssertEqual(selectedScope.labelKo, "선택한 봇만 · 2개")

        let allRow = UnifiedToolRowModel(
            summary: McpInstallSummary(
                installId: "mcp-all",
                titleKo: "GitHub",
                transport: "stdio",
                riskTier: "low",
                pinnedVersion: "1.0.0",
                enabled: true,
                targetBotIds: [],
                lastTestOk: true,
                lastToolCount: 4
            )
        )
        XCTAssertEqual(allRow.botScope.labelKo, "모든 허용된 봇")
        XCTAssertEqual(allRow.statusLabelKo, "정상")

        let selectedRow = UnifiedToolRowModel(
            summary: McpInstallSummary(
                installId: "mcp-one",
                titleKo: "Notion",
                transport: "https",
                riskTier: "medium",
                pinnedVersion: "2.0.0",
                enabled: true,
                targetBotIds: ["bot-a"],
                lastTestOk: false,
                lastToolCount: 0
            )
        )
        XCTAssertEqual(selectedRow.botScope.labelKo, "선택한 봇만 · 1개")
        XCTAssertEqual(selectedRow.statusLabelKo, "점검 필요")
        XCTAssertTrue(selectedRow.hasIssue)
    }

    func testHonestGmailImapAndThreadsCapabilities() {
        let gmail = ChannelCapability.resolve(kind: "gmail")
        XCTAssertTrue(gmail.canRead)
        XCTAssertTrue(gmail.canSearch)
        XCTAssertTrue(gmail.canSend)
        XCTAssertTrue(gmail.requiresApprovalForSend)
        XCTAssertFalse(gmail.isDraftOnly)
        XCTAssertEqual(gmail.summaryKo, "읽기 · 검색 · 승인 후 답장 발송")

        for kind in ["imap", "imap_smtp", "IMAP / SMTP", "smtp"] {
            let imap = ChannelCapability.resolve(kind: kind)
            XCTAssertTrue(imap.canRead)
            XCTAssertFalse(imap.canSend)
            XCTAssertFalse(imap.requiresApprovalForSend)
            XCTAssertEqual(imap.summaryKo, "읽기 전용 · SMTP 발송 미지원")
        }

        let threads = ChannelCapability.resolve(kind: "threads")
        XCTAssertTrue(threads.canRead)
        XCTAssertFalse(threads.canSend)
        XCTAssertTrue(threads.isDraftOnly)
        XCTAssertEqual(threads.summaryKo, "초안 전용")

        let connectedGmail = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "ch-gmail",
                kind: "gmail",
                label: "업무 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                accountLabel: "owner@example.com",
                scopes: ["https://www.googleapis.com/auth/gmail.send"],
                boundBotCount: 1
            )
        )
        XCTAssertFalse(connectedGmail.isCapabilityConfirmed)
        XCTAssertFalse(connectedGmail.capability.canSend)
        XCTAssertTrue(connectedGmail.capability.readOnlyMode)
        XCTAssertEqual(connectedGmail.capability.summaryKo, UnifiedConnectionsCopy.capabilityUnknownSummary)
        XCTAssertFalse(connectedGmail.requiresSendApprovalNote)

        let connectedImap = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "ch-imap",
                kind: "imap_smtp",
                label: "회사 메일",
                transportMode: "imap_smtp",
                state: "connected",
                hasCredentials: true,
                accountLabel: "mail@example.com",
                boundBotCount: 1
            )
        )
        XCTAssertFalse(connectedImap.requiresSendApprovalNote)
        XCTAssertEqual(connectedImap.capability.summaryKo, UnifiedConnectionsCopy.capabilityUnknownSummary)
        XCTAssertEqual(UserFacingCopy.channelName("imap_smtp"), "IMAP")

        let connectedThreads = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "ch-threads",
                kind: "threads",
                label: "브랜드 Threads",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                boundBotCount: 1
            )
        )
        XCTAssertFalse(connectedThreads.requiresSendApprovalNote)
        XCTAssertEqual(connectedThreads.capability.summaryKo, UnifiedConnectionsCopy.capabilityUnknownSummary)
    }

    func testExpiredChannelPreservesSettingsNoteAndHidesSendApprovalNote() {
        let expiredGmail = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "ch-gmail-expired",
                kind: "gmail",
                label: "개인 Gmail",
                transportMode: "oauth_polling",
                state: "error",
                hasCredentials: true,
                accountLabel: "me@example.com",
                boundBotCount: 2,
                lastError: "Token expired (HTTP 401)"
            )
        )
        XCTAssertTrue(expiredGmail.isExpired)
        XCTAssertEqual(expiredGmail.statusLabelKo, "다시 로그인 필요")
        XCTAssertEqual(expiredGmail.preservedSettingsNoteKo, "기존 봇·대화방 설정은 그대로 유지돼요")
        XCTAssertFalse(expiredGmail.requiresSendApprovalNote)
    }

    func testDesktopOnlyGuardAndHonestExternalBotRevokeBehavior() async {
        XCTAssertEqual(
            UnifiedConnectionsPolicy.desktopOnlyNotice,
            "새 연결과 자격 증명 설정은 Mac에서 할 수 있어요"
        )
        XCTAssertFalse(UnifiedConnectionsPolicy.canInstallOrEditCredentialsOnMobile)

        XCTAssertTrue(UnifiedConnectionsPolicy.isPermittedOnMobile(.viewStatus))
        XCTAssertTrue(UnifiedConnectionsPolicy.isPermittedOnMobile(.approveOutboundSend))
        XCTAssertTrue(UnifiedConnectionsPolicy.isPermittedOnMobile(.holdOutboundSend))
        XCTAssertTrue(UnifiedConnectionsPolicy.isPermittedOnMobile(.revokeExternalBot))

        XCTAssertFalse(UnifiedConnectionsPolicy.isPermittedOnMobile(.installMcpTool))
        XCTAssertFalse(UnifiedConnectionsPolicy.isPermittedOnMobile(.editCredentials))
        XCTAssertFalse(UnifiedConnectionsPolicy.isPermittedOnMobile(.connectChannelAccount))
        XCTAssertFalse(UnifiedConnectionsPolicy.isPermittedOnMobile(.issueExternalBotKey))

        let bot = ExternalBotRowModel(id: "ext-1", displayName: "외부 도우미")
        XCTAssertFalse(UnifiedConnectionsState.canShowRevokeButton(for: bot, hasServerCallback: false, isRevoked: false))
        XCTAssertTrue(UnifiedConnectionsState.canShowRevokeButton(for: bot, hasServerCallback: true, isRevoked: false))
        XCTAssertFalse(UnifiedConnectionsState.canShowRevokeButton(for: bot, hasServerCallback: true, isRevoked: true))

        var state = UnifiedConnectionsState()
        let noCallbackResult = await state.performExternalBotRevoke(id: "ext-1", callback: nil)
        XCTAssertFalse(noCallbackResult)
        XCTAssertFalse(state.revokedExternalBotIds.contains("ext-1"))
        XCTAssertTrue(state.revokingExternalBotIds.isEmpty)

        struct SimulatedRevokeFailure: Error {}
        let failedResult = await state.performExternalBotRevoke(id: "ext-1") { _ in
            throw SimulatedRevokeFailure()
        }
        XCTAssertFalse(failedResult)
        XCTAssertFalse(state.revokedExternalBotIds.contains("ext-1"))
        XCTAssertTrue(state.revokingExternalBotIds.isEmpty)
        XCTAssertNotNil(state.revokeErrorMessage)

        var revokedIds: [String] = []
        let successResult = await state.performExternalBotRevoke(id: "ext-1") { id in
            revokedIds.append(id)
        }
        XCTAssertTrue(successResult)
        XCTAssertEqual(revokedIds, ["ext-1"])
        XCTAssertTrue(state.revokedExternalBotIds.contains("ext-1"))
        XCTAssertTrue(state.revokingExternalBotIds.isEmpty)
        XCTAssertNil(state.revokeErrorMessage)
    }

    func testExternalBotDesktopCheckCopyAvoidsContradictoryEmptyClaim() {
        XCTAssertEqual(
            UnifiedConnectionsCopy.externalBotMobileListUnavailableNote,
            "연결된 외부 봇 목록과 연결·해제는 데스크톱(웹·Mac)에서 확인할 수 있어요."
        )
        XCTAssertFalse(UnifiedConnectionsCopy.externalBotMobileListUnavailableNote.contains("연결된 외부 봇이 없어요"))
        XCTAssertEqual(UnifiedConnectionsCopy.sendApprovalRequiredNote, "보내기 전 승인 필요")
        XCTAssertEqual(UnifiedConnectionsCopy.channelTicketsEntryTitle, "승인 티켓")
        XCTAssertEqual(UnifiedConnectionsCopy.channelInboundEntryTitle, "외부 수신")
    }

    @MainActor
    func testSnapshotPrefersAuthoritativeNilConnectorsErrorOverFallback() {
        let botsWithNilError = BotsStore(
            initialState: BotsState(connectors: [], connectorsError: nil),
            reducer: BotsReducer()
        ) { _, _ in }

        let authoritative = UnifiedConnectionsSnapshot.resolve(
            bots: botsWithNilError,
            fallbackInstalls: [],
            fallbackConnectors: [],
            fallbackError: "stale fallback error"
        )
        XCTAssertNil(authoritative.connectorsError)

        let fallback = UnifiedConnectionsSnapshot.resolve(
            bots: nil,
            fallbackInstalls: [],
            fallbackConnectors: [],
            fallbackError: "authoritative fallback error"
        )
        XCTAssertEqual(fallback.connectorsError, "authoritative fallback error")
    }

    @MainActor
    func testSnapshotDistinguishesMcpLoadErrorFromEmptyListAndToggleError() {
        let loadFailedBots = BotsStore(
            initialState: BotsState(
                mcpInstalls: [],
                mcpError: "도구 서버 응답 시간 초과",
                mcpErrorSource: .load
            ),
            reducer: BotsReducer()
        ) { _, _ in }
        let loadSnapshot = UnifiedConnectionsSnapshot.resolve(
            bots: loadFailedBots,
            fallbackInstalls: [],
            fallbackConnectors: [],
            fallbackError: nil
        )
        XCTAssertTrue(loadSnapshot.isMcpLoadError)
        XCTAssertEqual(loadSnapshot.mcpLoadErrorMessage, "도구 서버 응답 시간 초과")

        let loadBlankBots = BotsStore(
            initialState: BotsState(
                mcpInstalls: [],
                mcpError: "   ",
                mcpErrorSource: .load
            ),
            reducer: BotsReducer()
        ) { _, _ in }
        let blankSnapshot = UnifiedConnectionsSnapshot.resolve(
            bots: loadBlankBots,
            fallbackInstalls: [],
            fallbackConnectors: [],
            fallbackError: nil
        )
        XCTAssertTrue(blankSnapshot.isMcpLoadError)
        XCTAssertEqual(blankSnapshot.mcpLoadErrorMessage, UnifiedConnectionsCopy.toolLoadErrorFallbackDetail)

        let toggleFailedBots = BotsStore(
            initialState: BotsState(
                mcpInstalls: [],
                mcpError: "전환 실패",
                mcpErrorSource: .toggle
            ),
            reducer: BotsReducer()
        ) { _, _ in }
        let toggleSnapshot = UnifiedConnectionsSnapshot.resolve(
            bots: toggleFailedBots,
            fallbackInstalls: [],
            fallbackConnectors: [],
            fallbackError: nil
        )
        XCTAssertFalse(toggleSnapshot.isMcpLoadError)
        XCTAssertNil(toggleSnapshot.mcpLoadErrorMessage)
    }

    func testSettingsHubDetailNavigationPreservesConnectorsRootWhenSecondaryStackIsActive() {
        var page: DeskPreference? = .connectors
        var secondaryPage: DeskPreference?

        SettingsHubDetailNavigation.select(
            .device,
            initialPage: .connectors,
            page: &page,
            secondaryPage: &secondaryPage
        )
        XCTAssertEqual(page, .connectors)
        XCTAssertEqual(secondaryPage, .device)

        SettingsHubDetailNavigation.select(
            .accounts,
            initialPage: .connectors,
            page: &page,
            secondaryPage: &secondaryPage
        )
        XCTAssertEqual(page, .connectors)
        XCTAssertEqual(secondaryPage, .accounts)

        SettingsHubDetailNavigation.dismiss(
            initialPage: .connectors,
            page: &page,
            secondaryPage: &secondaryPage
        )
        XCTAssertEqual(page, .connectors)
        XCTAssertNil(secondaryPage)

        var hubPage: DeskPreference? = .connectors
        var hubSecondary: DeskPreference?
        SettingsHubDetailNavigation.select(
            .device,
            initialPage: nil,
            page: &hubPage,
            secondaryPage: &hubSecondary
        )
        XCTAssertEqual(hubPage, .device)
        XCTAssertNil(hubSecondary)

        SettingsHubDetailNavigation.dismiss(
            initialPage: nil,
            page: &hubPage,
            secondaryPage: &hubSecondary
        )
        XCTAssertNil(hubPage)
        XCTAssertNil(hubSecondary)
    }

    func testExternalBotCopyAndFaultLabelsAvoidInternalJargon() {
        let bot = ExternalBotRowModel(
            id: "ext-1",
            displayName: "외부 도우미",
            roomCount: 2,
            fault: ExternalBotFaultKind.parse("cooldown")
        )
        XCTAssertEqual(bot.permissionLabelKo, "읽기 전용 · 도구 실행 꺼짐")
        XCTAssertEqual(bot.fault, .rateLimited)
        XCTAssertEqual(bot.fault.labelKo, "잠시 쉬는 중")
        XCTAssertEqual(bot.scopeSummaryKo, "1:1 대화 · 허용된 대화방 2곳")

        let allVisibleStrings =
            UnifiedConnectionsTab.allCases.map(\.labelKo)
            + ExternalBotFaultKind.allCases.map(\.labelKo)
            + [
                UnifiedConnectionsCopy.screenTitle,
                UnifiedConnectionsCopy.desktopOnlyNotice,
                UnifiedConnectionsCopy.toolAllAllowedBots,
                UnifiedConnectionsCopy.toolSelectedBotsPrefix,
                UnifiedConnectionsCopy.gmailCapability,
                UnifiedConnectionsCopy.imapCapability,
                UnifiedConnectionsCopy.threadsCapability,
                UnifiedConnectionsCopy.expiredLoginLabel,
                UnifiedConnectionsCopy.expiredSettingsPreservedNote,
                UnifiedConnectionsCopy.externalBotPermissionBadge,
                UnifiedConnectionsCopy.externalBotDesktopCheckTitle,
                UnifiedConnectionsCopy.externalBotMobileListUnavailableNote,
                bot.permissionLabelKo,
                bot.scopeSummaryKo
            ]

        for text in allVisibleStrings {
            for forbidden in UnifiedConnectionsCopy.forbiddenJargonTokens {
                XCTAssertFalse(
                    text.contains(forbidden),
                    "Unexpected jargon '\(forbidden)' in '\(text)'"
                )
            }
        }

        let sanitized = ExternalBotFaultKind.sanitizeCopy("쿨다운 중 · 바인딩 실패 · executed=false")
        for forbidden in UnifiedConnectionsCopy.forbiddenJargonTokens {
            XCTAssertFalse(sanitized.contains(forbidden))
        }
    }

    func testCatalogMergesImapWithoutSmtpDuplicate() {
        let existing = ConnectorHealthSummary(
            id: "imap-1",
            kind: "imap_smtp",
            label: "업무 메일",
            transportMode: "imap_smtp",
            state: "connected",
            hasCredentials: true
        )
        let merged = UnifiedConnectionsCatalog.mergeChannels([existing])
        let imapEntries = merged.filter { $0.kind.lowercased().contains("imap") }
        XCTAssertEqual(imapEntries.count, 1)
        XCTAssertEqual(imapEntries.first?.capability.summaryKo, UnifiedConnectionsCopy.capabilityUnknownSummary)
        XCTAssertFalse(merged.contains { $0.title.contains("SMTP") })
    }

    func testCapabilitiesLoadCancellationRestoresPreviousStateAndIgnoresStaleResponses() async {
        let caps = ConnectionsCapabilities(
            channels: [
                ServerChannelCapability(
                    id: "gmail",
                    canReceive: true,
                    canDraft: true,
                    canSendAfterApproval: true,
                    supportsSmtp: false,
                    readOnlyMode: false,
                    requiresDesktopSetup: true,
                    supportsAutoIngest: false
                )
            ],
            mcp: McpConnectionsCapability(scopeModes: ["all_allowed_bots"], desktopOnlyInstall: true),
            externalBots: ExternalBotsCapability(
                pairingSupported: false,
                optInDefaultOff: true,
                fixedSecurityLocks: ["read_only"],
                oneClickRevoke: true,
                catalog: [ExternalBotCatalogEntry(id: "muse_ai", status: "planned")]
            )
        )
        let transportCancelled = DomainError.transportFailure(.other, "cancelled")

        let previousStates: [(UnifiedConnectionsCapabilitiesState, UnifiedConnectionsCapabilitiesState)] = [
            (.idle, .idle),
            (.loading, .idle),
            (.failed("이전 오류"), .failed("이전 오류")),
            (.loaded(caps), .loaded(caps))
        ]
        for (previous, expected) in previousStates {
            XCTAssertEqual(
                UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                    previous: previous,
                    result: .failure(transportCancelled),
                    isCurrent: true,
                    isTaskCancelled: true
                ),
                expected
            )
            XCTAssertEqual(
                UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                    previous: previous,
                    result: .success(caps),
                    isCurrent: true,
                    isTaskCancelled: true
                ),
                expected
            )
        }

        XCTAssertNil(
            UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: .idle,
                result: .failure(transportCancelled),
                isCurrent: false,
                isTaskCancelled: true
            )
        )
        XCTAssertNil(
            UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: .failed("이전 오류"),
                result: .success(caps),
                isCurrent: false,
                isTaskCancelled: true
            )
        )

        let cancelledTask = Task { () -> (UnifiedConnectionsCapabilitiesState?, UnifiedConnectionsCapabilitiesState?) in
            withUnsafeCurrentTask { task in
                task?.cancel()
            }
            let failureNext = UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: .idle,
                result: .failure(transportCancelled),
                isCurrent: true,
                isTaskCancelled: Task.isCancelled
            )
            let successNext = UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: .failed("이전 오류"),
                result: .success(caps),
                isCurrent: true,
                isTaskCancelled: Task.isCancelled
            )
            return (failureNext, successNext)
        }
        let (taskFailureNext, taskSuccessNext) = await cancelledTask.value
        XCTAssertEqual(taskFailureNext, .idle)
        XCTAssertEqual(taskSuccessNext, .failed("이전 오류"))

        XCTAssertEqual(
            UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: .idle,
                result: .failure(DomainError.transportFailure(.timedOut, "timed out")),
                isCurrent: true,
                isTaskCancelled: false,
                errorMessage: { _ in "시간 초과" }
            ),
            .failed("시간 초과")
        )
        XCTAssertEqual(
            UnifiedConnectionsCapabilitiesState.resolveAfterLoad(
                previous: .idle,
                result: .success(caps),
                isCurrent: true,
                isTaskCancelled: false
            ),
            .loaded(caps)
        )
    }

    func testGmailSendScopesIncludeApexMailAndCompose() {
        let caps = ConnectionsCapabilities(
            channels: [
                ServerChannelCapability(
                    id: "gmail",
                    canReceive: true,
                    canDraft: true,
                    canSendAfterApproval: true,
                    supportsSmtp: false,
                    readOnlyMode: false,
                    requiresDesktopSetup: true,
                    supportsAutoIngest: false
                )
            ],
            mcp: McpConnectionsCapability(scopeModes: ["all_allowed_bots"], desktopOnlyInstall: true),
            externalBots: ExternalBotsCapability(
                pairingSupported: false,
                optInDefaultOff: true,
                fixedSecurityLocks: ["read_only"],
                oneClickRevoke: true,
                catalog: [ExternalBotCatalogEntry(id: "muse_ai", status: "planned")]
            )
        )

        for scope in [
            "https://mail.google.com",
            "https://www.googleapis.com/auth/gmail.compose",
            " HTTPS://WWW.GOOGLEAPIS.COM/AUTH/GMAIL.COMPOSE "
        ] {
            let row = UnifiedChannelRowModel(
                summary: ConnectorHealthSummary(
                    id: "g-send",
                    kind: "gmail",
                    label: "업무 Gmail",
                    transportMode: "oauth_polling",
                    state: "connected",
                    hasCredentials: true,
                    scopes: ["https://www.googleapis.com/auth/gmail.readonly", scope]
                ),
                serverCapabilities: caps
            )
            XCTAssertTrue(row.capability.canSend, "Expected send capability for \(scope)")
            XCTAssertFalse(row.capability.readOnlyMode, "Expected non-read-only for \(scope)")
            XCTAssertTrue(row.requiresSendApprovalNote, "Expected approval note for \(scope)")
        }

        let readOnlyRow = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "g-ro",
                kind: "gmail",
                label: "읽기 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                scopes: ["https://www.googleapis.com/auth/gmail.readonly"]
            ),
            serverCapabilities: caps
        )
        XCTAssertFalse(readOnlyRow.capability.canSend)
        XCTAssertTrue(readOnlyRow.capability.readOnlyMode)
        XCTAssertFalse(readOnlyRow.requiresSendApprovalNote)
    }
}
