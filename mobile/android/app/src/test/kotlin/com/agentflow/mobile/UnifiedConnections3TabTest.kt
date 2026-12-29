package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class UnifiedConnections3TabTest {
    @get:Rule
    val compose = createComposeRule()

    private class FakeWorkspace(
        private val toolsList: List<CatalogTool> = emptyList(),
        private val installsList: List<InstalledTool> = emptyList(),
        private val connectorsList: List<ConnectorHealthSummary> = emptyList(),
        private val toolsFailure: Throwable? = null,
    ) : Workspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.failure(UnsupportedOperationException())
        override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> =
            toolsFailure?.let { Result.failure(it) } ?: Result.success(toolsList)
        override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(installsList)
        override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(connectorsList)
        override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
        override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(emptyList())
        override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> =
            Result.failure(AssertionError("read-only connections screen must not call edit"))
    }

    private fun hostProfile() = HostProfile(
        id = "mac-1",
        displayName = "Mac Studio",
        baseUrl = "https://mac-1.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1_700_000_000_000L,
    )

    @Test
    fun mcpBotScopeLabelFormatsZeroAndSelectedCounts() {
        assertEquals("모든 허용된 봇", mcpBotScopeLabel(0))
        assertEquals("모든 허용된 봇", mcpBotScopeLabel(emptyList()))
        assertEquals("선택한 봇만 (2개)", mcpBotScopeLabel(2))
        assertEquals("선택한 봇만 (3개)", mcpBotScopeLabel(listOf("a", "b", "c")))
    }

    @Test
    fun channelCapabilitiesDistinguishGmailScopesImapAndThreadsHonestly() {
        val gmail = channelCapabilityFor(ExternalConnectorKind.GMAIL)
        assertEquals("읽기 · 검색 · 승인 후 답장 발송", gmail.summaryKo)
        assertTrue(gmail.canRead)
        assertTrue(gmail.canSearch)
        assertTrue(gmail.canApproveSend)
        assertTrue(gmail.supportsOutboundSend)

        val gmailReadOnlyAccount = ConnectorHealthSummary(
            id = "gmail-ro",
            kind = ExternalConnectorKind.GMAIL,
            label = "읽기 Gmail",
            transportMode = "oauth_polling",
            state = ExternalConnectorState.CONNECTED,
            hasCredentials = true,
            scopes = persistentListOf("openid", "https://www.googleapis.com/auth/gmail.readonly"),
        )
        val gmailReadOnly = channelCapabilityFor(ExternalConnectorKind.GMAIL, gmailReadOnlyAccount)
        assertEquals("읽기 · 검색 전용 · 발송 권한 없음", gmailReadOnly.summaryKo)
        assertTrue(gmailReadOnly.canRead)
        assertTrue(gmailReadOnly.canSearch)
        assertFalse(gmailReadOnly.canApproveSend)
        assertFalse(gmailReadOnly.supportsOutboundSend)
        assertFalse(canApproveOutgoingSend(ServiceEntry("Gmail", ServiceGroup.MAIL, account = gmailReadOnlyAccount, kind = ExternalConnectorKind.GMAIL)))

        val gmailSendAccount = gmailReadOnlyAccount.copy(
            id = "gmail-rw",
            scopes = persistentListOf("https://www.googleapis.com/auth/gmail.readonly", "https://www.googleapis.com/auth/gmail.send"),
        )
        val gmailSend = channelCapabilityFor(ExternalConnectorKind.GMAIL, gmailSendAccount)
        assertEquals("읽기 · 검색 · 승인 후 답장 발송", gmailSend.summaryKo)
        assertTrue(gmailSend.canApproveSend)
        assertTrue(canApproveOutgoingSend(ServiceEntry("Gmail", ServiceGroup.MAIL, account = gmailSendAccount, kind = ExternalConnectorKind.GMAIL)))

        val gmailEmptyScopesAccount = gmailReadOnlyAccount.copy(
            id = "gmail-empty-scopes",
            scopes = persistentListOf(),
        )
        val gmailEmptyScopesEntry = ServiceEntry("Gmail", ServiceGroup.MAIL, account = gmailEmptyScopesAccount, kind = ExternalConnectorKind.GMAIL)
        val gmailEmptyScopes = channelCapabilityFor(ExternalConnectorKind.GMAIL, gmailEmptyScopesAccount)
        assertEquals("읽기 · 검색 전용 · 발송 권한 없음", gmailEmptyScopes.summaryKo)
        assertEquals("읽기 · 검색 전용 · 발송 권한 없음", gmailEmptyScopesEntry.detail)
        assertFalse(gmailEmptyScopes.canApproveSend)
        assertFalse(gmailEmptyScopes.supportsOutboundSend)
        assertFalse(gmailEmptyScopesEntry.canApproveSend)
        assertFalse(canApproveOutgoingSend(gmailEmptyScopesEntry))

        val gmailInvalidScopeAccount = gmailReadOnlyAccount.copy(
            id = "gmail-invalid-scope",
            scopes = persistentListOf("https://mail.google.com.invalid"),
        )
        val gmailInvalidScopeEntry = ServiceEntry("Gmail", ServiceGroup.MAIL, account = gmailInvalidScopeAccount, kind = ExternalConnectorKind.GMAIL)
        val gmailInvalidScope = channelCapabilityFor(ExternalConnectorKind.GMAIL, gmailInvalidScopeAccount)
        assertEquals("읽기 · 검색 전용 · 발송 권한 없음", gmailInvalidScope.summaryKo)
        assertFalse(gmailInvalidScope.canApproveSend)
        assertFalse(gmailInvalidScope.supportsOutboundSend)
        assertFalse(canApproveOutgoingSend(gmailInvalidScopeEntry))

        val gmailFullScopeAccount = gmailReadOnlyAccount.copy(
            id = "gmail-full-scope",
            scopes = persistentListOf("https://mail.google.com/"),
        )
        val gmailFullScope = channelCapabilityFor(ExternalConnectorKind.GMAIL, gmailFullScopeAccount)
        assertEquals("읽기 · 검색 · 승인 후 답장 발송", gmailFullScope.summaryKo)
        assertTrue(gmailFullScope.canApproveSend)
        assertTrue(gmailFullScope.supportsOutboundSend)
        assertTrue(canApproveOutgoingSend(ServiceEntry("Gmail", ServiceGroup.MAIL, account = gmailFullScopeAccount, kind = ExternalConnectorKind.GMAIL)))

        val imap = channelCapabilityFor(ExternalConnectorKind.IMAP_SMTP)
        assertEquals("읽기 전용 · SMTP 발송 미지원", imap.summaryKo)
        assertTrue(imap.canRead)
        assertTrue(imap.canSearch)
        assertFalse(imap.canApproveSend)
        assertFalse(imap.supportsOutboundSend)

        val threads = channelCapabilityFor(ExternalConnectorKind.THREADS)
        assertEquals("초안 전용", threads.summaryKo)
        assertTrue(threads.canDraft)
        assertFalse(threads.canApproveSend)
        assertFalse(threads.supportsOutboundSend)

        val imapSummary = ConnectorHealthSummary(
            id = "imap-1",
            kind = ExternalConnectorKind.IMAP_SMTP,
            label = "회사 메일",
            transportMode = "imap_smtp",
            state = ExternalConnectorState.CONNECTED,
            hasCredentials = true,
        )
        assertFalse(imapSummary.transportLabelKo.contains("SMTP", ignoreCase = true))
    }

    @Test
    fun authExpiryAndDisconnectedFilterDoNotOverlapOrMisclassifyConnected() {
        val expired = ConnectorHealthSummary(
            id = "g-exp",
            kind = ExternalConnectorKind.GMAIL,
            label = "업무 Gmail",
            transportMode = "oauth_polling",
            state = ExternalConnectorState.ERROR,
            hasCredentials = false,
            lastError = "token expired",
        )
        val connectedWithStaleError = expired.copy(
            id = "g-stale",
            state = ExternalConnectorState.CONNECTED,
            hasCredentials = true,
            lastError = "401 unauthorized",
        )
        val connectedMissingCredentials = expired.copy(
            id = "g-nocred",
            state = ExternalConnectorState.CONNECTED,
            hasCredentials = false,
            lastError = null,
        )
        val disconnectedExpired = expired.copy(
            id = "g-disc-exp",
            state = ExternalConnectorState.DISCONNECTED,
            hasCredentials = false,
            lastError = "token expired",
        )
        val disconnectedPlain = expired.copy(
            id = "g-disc-plain",
            state = ExternalConnectorState.DISCONNECTED,
            hasCredentials = false,
            lastError = null,
        )
        val healthy = expired.copy(state = ExternalConnectorState.CONNECTED, hasCredentials = true, lastError = null)

        assertTrue(isChannelAuthExpired(expired))
        assertEquals("다시 로그인 필요", channelStatusLabel(expired))
        assertEquals("기존 봇과 방 설정은 유지돼요", channelPreservedSettingsNote(expired))
        assertFalse(isChannelAuthExpired(connectedWithStaleError))
        assertEquals("연결됨", channelStatusLabel(connectedWithStaleError))
        assertTrue(isChannelAuthExpired(connectedMissingCredentials))
        assertFalse(isChannelAuthExpired(healthy))
        assertEquals("연결됨", channelStatusLabel(healthy))
        assertNull(channelPreservedSettingsNote(healthy))

        val entries = serviceEntries(emptyList(), emptyList(), listOf(disconnectedExpired, disconnectedPlain))
        assertEquals(listOf("account:g-disc-exp"), DirectoryFilter(state = "다시 로그인 필요").apply(entries).map { it.key })
        val disconnectedKeys = DirectoryFilter(state = "미연결").apply(entries).map { it.key }
        assertTrue(disconnectedKeys.contains("account:g-disc-plain"))
        assertFalse(disconnectedKeys.contains("account:g-disc-exp"))
    }

    @Test
    fun externalBotFaultLabelsUseNaturalKoreanWithoutJargon() {
        val rawCodes = listOf(
            null,
            "cooldown",
            "rate_limit",
            "quota_exceeded",
            "subscription_paused",
            "auth_expired",
            "binding_missing",
            "executed=false",
            "disconnected",
            "offline",
            "unexpected_code",
        )
        val labels = rawCodes.map(::externalBotFaultLabelKo)
        val forbidden = listOf("쿨다운", "바인딩", "executed=false")
        labels.forEach { label ->
            forbidden.forEach { banned ->
                assertFalse("unexpected banned token '$banned' in '$label'", label.contains(banned))
            }
        }
        assertEquals("잠시 기다리는 중", externalBotFaultLabelKo("cooldown"))
        assertEquals("한도 도달", externalBotFaultLabelKo("quota_exceeded"))
        assertEquals("대화방 연결 필요", externalBotFaultLabelKo("binding_missing"))
        assertEquals("도구 실행 꺼짐", externalBotFaultLabelKo("executed=false"))
        assertEquals("다시 로그인 필요", externalBotFaultLabelKo("auth_expired"))
        assertEquals("구독 중지됨", externalBotFaultLabelKo("subscription_paused"))
        assertEquals("상태 확인 필요", externalBotFaultLabelKo("unexpected_code"))
    }

    @Test
    fun unifiedThreeTabScreenRendersHonestCopyWith48dpTargetsAndNoSwitches() {
        val tools = listOf(
            CatalogTool("github", "GitHub", "저장소 조회", "GitHub", "streamable-http", "read_only"),
            CatalogTool("notion", "Notion", "문서 검색", "Notion", "streamable-http", "mutating_requires_approval"),
        )
        val installs = listOf(
            InstalledTool("i-1", "github", "GitHub", enabled = true, tested = true, botCount = 0),
            InstalledTool("i-2", "notion", "Notion", enabled = true, tested = true, botCount = 2),
        )
        val accounts = listOf(
            ConnectorHealthSummary(
                id = "gmail-1",
                kind = ExternalConnectorKind.GMAIL,
                label = "개인 메일",
                transportMode = "oauth_polling",
                state = ExternalConnectorState.CONNECTED,
                hasCredentials = true,
                scopes = persistentListOf("https://www.googleapis.com/auth/gmail.readonly", "https://www.googleapis.com/auth/gmail.send"),
            ),
            ConnectorHealthSummary(
                id = "gmail-ro",
                kind = ExternalConnectorKind.GMAIL,
                label = "읽기 메일",
                transportMode = "oauth_polling",
                state = ExternalConnectorState.CONNECTED,
                hasCredentials = true,
                scopes = persistentListOf("https://www.googleapis.com/auth/gmail.readonly"),
            ),
            ConnectorHealthSummary(
                id = "imap-1",
                kind = ExternalConnectorKind.IMAP_SMTP,
                label = "사내 IMAP",
                transportMode = "imap_smtp",
                state = ExternalConnectorState.CONNECTED,
                hasCredentials = true,
            ),
            ConnectorHealthSummary(
                id = "threads-1",
                kind = ExternalConnectorKind.THREADS,
                label = "브랜드 Threads",
                transportMode = "oauth_rest",
                state = ExternalConnectorState.CONNECTED,
                hasCredentials = true,
            ),
            ConnectorHealthSummary(
                id = "slack-exp",
                kind = ExternalConnectorKind.SLACK,
                label = "팀 Slack",
                transportMode = "socket",
                state = ExternalConnectorState.ERROR,
                hasCredentials = false,
                lastError = "401 unauthorized",
            ),
        )
        val externalBots = listOf(
            ExternalBotEntry(
                id = "ext-1",
                name = "도움 봇",
                connected = true,
                allowedRoomCount = 2,
                rawFaultCode = "cooldown",
            ),
        )
        var approvalsOpened = 0
        val vm = WorkspaceViewModel(
            FakeWorkspace(tools, installs, accounts),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = hostProfile(),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        externalBots = externalBots,
                        onOpenApprovals = { approvalsOpened += 1 },
                        onRevokeExternalBot = {},
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNodeWithText("연결").assertIsDisplayed()
        compose.onNodeWithTag("connections-desktop-only-notice").assertIsDisplayed()
        compose.onNodeWithText("새 연결과 자격 증명 설정은 Mac에서 할 수 있어요").assertIsDisplayed()
        compose.onNodeWithText("이 기기에서는 상태 확인과 발송 승인·보류만 할 수 있어요. 새 연결과 연결 해제는 Mac에서 할 수 있어요.").assertIsDisplayed()
        compose.onAllNodes(isToggleable()).assertCountEquals(0)

        listOf(
            "connections-tab-tools",
            "connections-tab-channels",
            "connections-tab-external-bots",
        ).forEach { tag ->
            compose.onNodeWithTag(tag).assertIsDisplayed().assertHeightIsAtLeast(48.dp)
        }
        compose.onNodeWithTag("connections-tab-tools").assert(hasText("도구"))
        compose.onNodeWithTag("connections-tab-channels").assert(hasText("채널"))
        compose.onNodeWithTag("connections-tab-external-bots").assert(hasText("외부 봇"))

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-entry-install:i-1"))
        compose.onNodeWithText("모든 허용된 봇", substring = true).assertIsDisplayed()
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-entry-install:i-2"))
        compose.onNodeWithText("선택한 봇만 (2개)", substring = true).assertIsDisplayed()

        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasTestTag("connections-tabs"))
        compose.onNodeWithTag("connections-tab-channels").performClick()
        compose.waitForIdle()
        compose.onAllNodes(isToggleable()).assertCountEquals(0)

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-entry-account:gmail-ro"))
        compose.onNodeWithTag("connections-entry-account:gmail-ro", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("읽기 · 검색 전용 · 발송 권한 없음")))
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-entry-account:gmail-1"))
        compose.onNodeWithText("읽기 · 검색 · 승인 후 답장 발송").assertIsDisplayed()
        compose.onNodeWithTag("connections-entry-account:gmail-1").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("connections-detail-send-approval")
            .assertIsDisplayed()
            .assertHeightIsAtLeast(48.dp)
            .performClick()
        assertEquals(1, approvalsOpened)
        compose.onNodeWithText("Gmail · 개인 메일").assertIsDisplayed()
        compose.onNodeWithTag("connections-detail-summary").assertIsDisplayed()
        compose.onNodeWithText("발송 승인·보류 보기").assertIsDisplayed()
        compose.onNodeWithTag("connections-detail-revoke-mac-only").assertIsDisplayed()
        compose.onAllNodesWithText("연결을 해제할까요?").assertCountEquals(0)
    }

    @Test
    fun imapDetailHasNoSendActionAndExternalBotsSupportQuietRevokeShell() {
        val accounts = listOf(
            ConnectorHealthSummary(
                id = "imap-1",
                kind = ExternalConnectorKind.IMAP_SMTP,
                label = "사내 IMAP",
                transportMode = "imap_smtp",
                state = ExternalConnectorState.CONNECTED,
                hasCredentials = true,
            ),
            ConnectorHealthSummary(
                id = "threads-1",
                kind = ExternalConnectorKind.THREADS,
                label = "브랜드 Threads",
                transportMode = "oauth_rest",
                state = ExternalConnectorState.CONNECTED,
                hasCredentials = true,
            ),
            ConnectorHealthSummary(
                id = "slack-exp",
                kind = ExternalConnectorKind.SLACK,
                label = "팀 Slack",
                transportMode = "socket",
                state = ExternalConnectorState.ERROR,
                hasCredentials = false,
                lastError = "token expired",
            ),
        )
        val externalBots = listOf(
            ExternalBotEntry(
                id = "ext-1",
                name = "도움 봇",
                connected = true,
                allowedRoomCount = 2,
                rawFaultCode = "binding_missing",
            ),
        )
        val vm = WorkspaceViewModel(
            FakeWorkspace(connectorsList = accounts),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = hostProfile(),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "채널",
                        externalBots = externalBots,
                        onOpenApprovals = {},
                        onRevokeExternalBot = {},
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-entry-account:slack-exp"))
        compose.onNodeWithTag("connections-entry-account:slack-exp", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("다시 로그인 필요")))
            .assert(hasAnyDescendant(hasText("기존 봇과 방 설정은 유지돼요")))

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-entry-account:imap-1"))
        compose.onNodeWithText("읽기 전용 · SMTP 발송 미지원").assertIsDisplayed()
        compose.onNodeWithTag("connections-entry-account:imap-1").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("connections-detail-send-approval").assertDoesNotExist()
        compose.onAllNodesWithText("발송 승인·보류 보기").assertCountEquals(0)
        compose.onNodeWithText("이 채널은 읽기 전용이에요. 발송과 답장은 지원하지 않아요.").assertIsDisplayed()
    }

    @Test
    fun externalBotsTabShowsReadOnlyCopyNaturalFaultAndRevokeAlert() {
        val externalBots = listOf(
            ExternalBotEntry(
                id = "ext-1",
                name = "도움 봇",
                connected = true,
                allowedRoomCount = 1,
                rawFaultCode = "cooldown",
            ),
        )
        var revokedId: String? = null
        val vm = WorkspaceViewModel(
            FakeWorkspace(),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = hostProfile(),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "외부 봇",
                        externalBots = externalBots,
                        onRevokeExternalBot = { revokedId = it },
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNodeWithText("읽기 전용 · 도구 실행 꺼짐").assertIsDisplayed()
        compose.onNodeWithText("잠시 기다리는 중").assertIsDisplayed()
        compose.onAllNodesWithText("쿨다운", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("바인딩", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("executed=false", substring = true).assertCountEquals(0)
        compose.onNodeWithText("연결 해제").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("nara-part-alert").assertIsDisplayed()
        compose.onNode(hasText("연결 해제") and hasAnyAncestor(hasTestTag("nara-part-alert")))
            .performClick()
        compose.waitForIdle()
        assertEquals("ext-1", revokedId)
    }

    @Test
    fun externalBotsWithoutRevokeCallbackAndErrorRetryRespectHonestCopyAnd48dpTarget() {
        val externalBots = listOf(
            ExternalBotEntry(
                id = "ext-ro",
                name = "조회 봇",
                connected = true,
                allowedRoomCount = 1,
            ),
        )
        val vm = WorkspaceViewModel(
            FakeWorkspace(toolsFailure = IllegalStateException("서버 응답 오류")),
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = hostProfile(),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        externalBots = externalBots,
                        onRevokeExternalBot = null,
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("connections-tools-error"))
        compose.onNode(hasText("다시 시도") and hasAnyAncestor(hasTestTag("connections-tools-error")))
            .assertIsDisplayed()
            .assertHeightIsAtLeast(48.dp)

        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasTestTag("connections-tabs"))
        compose.onNodeWithTag("connections-tab-external-bots").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("connections-external-bot-ext-ro", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText(ConnectionsCopy.REVOKE_DESKTOP_ONLY_BODY)))
        compose.onAllNodesWithText("연결 해제").assertCountEquals(0)
        compose.onNodeWithTag("nara-part-alert").assertDoesNotExist()
    }
}
