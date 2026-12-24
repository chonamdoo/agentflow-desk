package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.network.api.ChannelPairingsResponseDto
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.ChannelPairingsMapper
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelPairingItem
import com.agentflow.mobile.domain.repository.ChannelPairingKind
import com.agentflow.mobile.domain.repository.ChannelPairingScope
import com.agentflow.mobile.domain.repository.ChannelPairingStatus
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.IOException
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ChannelPairingsUiTest {
    @get:Rule
    val compose = createComposeRule()

    private class FakeWorkspace(
        var pairingsLoader: suspend (HostProfile) -> Result<ChannelPairingsOverview> = {
            Result.success(ChannelPairingsOverview())
        },
    ) : Workspace {
        val loadedHosts = mutableListOf<HostProfile>()
        var editCalls = 0

        override suspend fun channelPairings(host: HostProfile): Result<ChannelPairingsOverview> {
            loadedHosts += host
            return pairingsLoader(host)
        }

        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.failure(UnsupportedOperationException())
        override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.success(emptyList())
        override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(emptyList())
        override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(emptyList())
        override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
        override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(emptyList())
        override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> {
            editCalls += 1
            return Result.failure(AssertionError("read-only channel pairings must not call edit"))
        }
    }

    private fun host(id: String, name: String) = HostProfile(
        id = id,
        displayName = name,
        baseUrl = "https://$id.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1700000000000L,
    )

    private fun viewModelFor(fake: FakeWorkspace): WorkspaceViewModel =
        WorkspaceViewModel(fake, DevicePrefs(RuntimeEnvironment.getApplication()))

    @Test
    fun expiredConnectionListShowsOneLineInsteadOfARowPerSource() {
        val expired = IllegalStateException("연결이 만료됐어요. 다시 연결해 주세요.")
        val fake = object : Workspace by FakeWorkspace() {
            override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.failure(expired)
            override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.failure(expired)
            override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.failure(expired)
        }
        val vm = WorkspaceViewModel(fake, DevicePrefs(RuntimeEnvironment.getApplication()))

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "탐색",
                        onReconnectExpired = {},
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onAllNodesWithText("연결이 만료됐어요. 다시 연결해 주세요.").assertCountEquals(1)
        compose.onAllNodesWithText("설치 상태").assertCountEquals(0)
    }

    @Test
    fun expiredPairingTabShowsOneLineInsteadOfARedCard() {
        val fake = FakeWorkspace { Result.failure(UnauthorizedSessionException()) }
        val vm = viewModelFor(fake)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                        onReconnectExpired = {},
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onAllNodesWithText("연결이 만료됐어요. 다시 연결해 주세요.").assertCountEquals(1)
        compose.onAllNodesWithTag("channel-pairings-error").assertCountEquals(0)
        compose.onAllNodesWithTag("channel-pairings-retry").assertCountEquals(0)
    }

    @Test
    fun pairingTabRendersReadOnlyChannelPairingsWithoutOpeningDeviceQrOrWriting() {
        val sample = ChannelPairingsOverview(
            pending = listOf(
                ChannelPairingItem(
                    kind = ChannelPairingKind.TELEGRAM,
                    status = ChannelPairingStatus.PENDING,
                    scopes = listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.ACTION_APPROVE),
                    allowedProjectCount = 2,
                    expiresAtEpochMs = 1780301700000L,
                ),
            ),
            connected = listOf(
                ChannelPairingItem(
                    kind = ChannelPairingKind.SLACK,
                    status = ChannelPairingStatus.OWNER_CONNECTED,
                    scopes = listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.REQUEST_START),
                    allowedProjectCount = 0,
                ),
            ),
        )
        val fake = FakeWorkspace { Result.success(sample) }
        val vm = viewModelFor(fake)
        var qrClicks = 0

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = { qrClicks += 1 },
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "탐색",
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNodeWithText("페어링").performClick()
        compose.waitForIdle()

        assertEquals(0, qrClicks)
        assertEquals(0, fake.editCalls)
        assertEquals(1, fake.loadedHosts.size)

        compose.onNodeWithText("채널 페어링").assertExists()
        compose.onNodeWithTag("channel-pairings-mac-notice").assertExists()
        compose.onNodeWithText("승인과 관리는 Mac에서 진행하세요").assertExists()
        compose.onNodeWithText("승인 대기 · 1").assertExists()
        compose.onNodeWithTag("channel-pairing-pending-0", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("Telegram")))
            .assert(hasAnyDescendant(hasText("허용 프로젝트 2개")))
            .assert(hasAnyDescendant(hasText("승인 대기")))

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairing-connected-0"))
        compose.onNodeWithText("연결된 채널 · 1").assertExists()
        compose.onNodeWithTag("channel-pairing-connected-0", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("Slack")))
            .assert(hasAnyDescendant(hasText("모든 프로젝트")))
            .assert(hasAnyDescendant(hasText("소유자 연결")))

        for (forbiddenAction in listOf("승인하기", "요청 승인", "페어링 요청", "연결 해제하기", "코드 입력")) {
            compose.onNodeWithText(forbiddenAction).assertDoesNotExist()
        }

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairings-device-qr"))
        compose.onNodeWithTag("channel-pairings-device-qr")
            .assertExists()
            .assertHeightIsAtLeast(48.dp)
            .performClick()
        assertEquals(1, qrClicks)
        assertEquals(0, fake.editCalls)
    }

    @Test
    fun realMappingOmitsUntrustedNamesSensitiveStringsAndMalformedKindsInUi() {
        val rawPayload = """
            {
              "pending": [
                {
                  "id": "pend-raw-1",
                  "pairingId": "pair_raw_secret_1",
                  "status": "pending",
                  "provider": "telegram",
                  "senderId": "8844221100",
                  "displayName": "010 1234 5678로 연락",
                  "name": "긴급 연락",
                  "requestedScopes": ["board:read", "action:approve"],
                  "allowedProjects": ["proj_secret_1"],
                  "expiresAt": "2026-06-01T08:15:00Z"
                },
                {
                  "id": "pend-raw-2",
                  "pairingId": "pair_raw_secret_2",
                  "status": "pending",
                  "provider": "010 1234 5678로 연락",
                  "senderId": "77665544",
                  "displayName": "OTP 123 456",
                  "requestedScopes": ["evil:write"]
                }
              ],
              "pairings": [
                {
                  "id": "conn-raw-1",
                  "provider": "slack",
                  "senderId": "U04OWNER99",
                  "displayName": "민수 (운영 채널)",
                  "name": "운영 슬랙",
                  "scopes": ["board:read"],
                  "isOwner": true
                },
                {
                  "id": "conn-raw-2",
                  "provider": "discord",
                  "senderId": "55667788",
                  "displayName": "1234 5678",
                  "scopes": ["board:read"],
                  "isOwner": false
                },
                {
                  "id": "conn-raw-3",
                  "provider": "webhook",
                  "senderId": "wh-raw-3",
                  "displayName": "운영팀 배포 알림",
                  "scopes": ["board:read"],
                  "isOwner": false
                },
                {
                  "id": "conn-raw-4",
                  "provider": "unknown_bridge_evil",
                  "senderId": "bridge-raw-4",
                  "displayName": "cds_secret_token_value",
                  "scopes": ["board:read", "evil:write"],
                  "allowedProjects": ["proj_secret_1"],
                  "isOwner": false
                },
                {
                  "id": "conn-raw-revoked",
                  "provider": "matrix",
                  "senderId": "@revoked:matrix.example",
                  "displayName": "해제된 매트릭스",
                  "scopes": ["board:read"],
                  "revokedAt": "2026-05-02T08:00:00Z"
                }
              ]
            }
        """.trimIndent()
        val json = NetworkModule.provideJson()
        val mapped = ChannelPairingsMapper.map(
            json.decodeFromString(ChannelPairingsResponseDto.serializer(), rawPayload),
        )
        val fake = FakeWorkspace { Result.success(mapped) }
        val vm = viewModelFor(fake)

        val forbiddenUiStrings = listOf(
            "010 1234 5678로 연락",
            "010 1234",
            "긴급 연락",
            "OTP 123 456",
            "1234 5678",
            "민수 (운영 채널)",
            "민수",
            "운영 슬랙",
            "운영팀 배포 알림",
            "unknown_bridge_evil",
            "cds_secret_token_value",
            "evil:write",
            "proj_secret_1",
            "8844221100",
            "pair_raw_secret_1",
            "해제된 매트릭스",
        )

        fun assertNoForbiddenTextVisible() {
            forbiddenUiStrings.forEach { forbidden ->
                compose.onAllNodesWithText(forbidden, substring = true).assertCountEquals(0)
            }
        }

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                    )
                }
            }
        }
        compose.waitForIdle()

        val expectedCards = listOf(
            Triple("channel-pairing-pending-0", "Telegram", "승인 대기"),
            Triple("channel-pairing-pending-1", "외부 채널", "승인 대기"),
            Triple("channel-pairing-connected-0", "Slack", "소유자 연결"),
            Triple("channel-pairing-connected-1", "Discord", "연결됨"),
            Triple("channel-pairing-connected-2", "웹훅", "연결됨"),
            Triple("channel-pairing-connected-3", "외부 채널", "연결됨"),
        )

        expectedCards.forEach { (tag, expectedKindLabel, expectedStatusLabel) ->
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasTestTag(tag))
            compose.waitForIdle()
            compose.onNodeWithTag(tag, useUnmergedTree = true)
                .assert(hasAnyDescendant(hasText(expectedKindLabel)))
                .assert(hasAnyDescendant(hasText(expectedStatusLabel)))
            assertNoForbiddenTextVisible()
        }

        compose.onNodeWithTag("channel-pairing-connected-3", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("허용 프로젝트 1개")))
            .assert(hasAnyDescendant(hasText("추가 권한", substring = true)))
        assertEquals(0, fake.editCalls)
    }

    @Test
    fun landingListSeparatesChannelPairingsFromDeviceQrOnboarding() {
        val fake = FakeWorkspace { Result.success(ChannelPairingsOverview()) }
        val vm = viewModelFor(fake)
        var qrClicks = 0

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = { qrClicks += 1 },
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNodeWithText("이 기기 QR 연결").performScrollTo().assertExists().performClick()
        assertEquals(1, qrClicks)

        compose.onNodeWithText("채널 페어링").performScrollTo().assertExists().performClick()
        compose.waitForIdle()
        assertEquals(1, qrClicks)
        compose.onNodeWithTag("channel-pairings-empty").assertExists()
        assertEquals(0, fake.editCalls)
        assertEquals(
            "연결이 만료됐어요. 다시 연결해 주세요.",
            channelPairingErrorMessage(UnauthorizedSessionException()),
        )
        listOf(
            RuntimeException("010 1234 5678로 연락"),
            IllegalStateException("OTP 123 456"),
            IOException("1234 5678"),
        ).forEach { err ->
            val mapped = channelPairingErrorMessage(err)
            assertFalse(mapped.contains("010 1234"))
            assertFalse(mapped.contains("OTP 123 456"))
            assertFalse(mapped.contains("1234 5678"))
        }
    }

    @Test
    fun handlesLoadingErrorRetryAndEmptyStatesWithAccessibleTargets() {
        val gate = CompletableDeferred<Result<ChannelPairingsOverview>>()
        var attempt = 0
        val fake = FakeWorkspace {
            attempt += 1
            when (attempt) {
                1 -> gate.await()
                2 -> Result.success(ChannelPairingsOverview())
                else -> Result.success(ChannelPairingsOverview())
            }
        }
        val vm = viewModelFor(fake)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.onNodeWithTag("channel-pairings-loading").assertExists()

        compose.runOnIdle {
            gate.complete(
                Result.failure(
                    IOException("연결이 끊겼습니다. token=cds_secret_leak 010 1234 5678로 연락 OTP 123 456 1234 5678"),
                ),
            )
        }
        compose.waitForIdle()

        compose.onNodeWithTag("channel-pairings-error").assertExists()
        compose.onAllNodesWithText("cds_secret_leak", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("010 1234", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("OTP 123 456", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("1234 5678", substring = true).assertCountEquals(0)
        compose.onNodeWithTag("channel-pairings-retry")
            .assertExists()
            .assertHeightIsAtLeast(48.dp)
            .performClick()
        compose.waitForIdle()

        compose.onNodeWithTag("channel-pairings-empty").assertExists()
        assertEquals(2, attempt)
        assertEquals(0, fake.editCalls)
    }

    @Test
    fun switchingHostDiscardsPreviousHostPairingsAndDropsLateResponse() {
        val gateA = CompletableDeferred<Result<ChannelPairingsOverview>>()
        val gateB = CompletableDeferred<Result<ChannelPairingsOverview>>()
        val hostA = host("mac-a", "Mac A")
        val hostB = host("mac-b", "Mac B")
        val fake = FakeWorkspace { target ->
            if (target.id == hostA.id) gateA.await() else gateB.await()
        }
        val vm = viewModelFor(fake)
        var currentHost by mutableStateOf(hostA)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = currentHost,
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                    )
                }
            }
        }
        compose.waitForIdle()

        compose.runOnIdle { currentHost = hostB }
        compose.waitForIdle()
        compose.onNodeWithTag("channel-pairings-loading").assertExists()

        compose.runOnIdle {
            gateA.complete(
                Result.success(
                    ChannelPairingsOverview(
                        connected = listOf(
                            ChannelPairingItem(
                                kind = ChannelPairingKind.SLACK,
                                status = ChannelPairingStatus.CONNECTED,
                                scopes = listOf(ChannelPairingScope.BOARD_READ),
                                allowedProjectCount = 0,
                            ),
                        ),
                    ),
                ),
            )
        }
        compose.waitForIdle()
        compose.onNodeWithText("Slack").assertDoesNotExist()
        compose.onNodeWithTag("channel-pairings-loading").assertExists()

        compose.runOnIdle {
            gateB.complete(
                Result.success(
                    ChannelPairingsOverview(
                        connected = listOf(
                            ChannelPairingItem(
                                kind = ChannelPairingKind.TELEGRAM,
                                status = ChannelPairingStatus.CONNECTED,
                                scopes = listOf(ChannelPairingScope.BOARD_READ),
                                allowedProjectCount = 0,
                            ),
                        ),
                    ),
                ),
            )
        }
        compose.waitForIdle()

        compose.onNodeWithText("Slack").assertDoesNotExist()
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairing-connected-0"))
        compose.onNodeWithTag("channel-pairing-connected-0", useUnmergedTree = true)
            .assert(hasAnyDescendant(hasText("Telegram")))
        assertEquals(0, fake.editCalls)
    }

    @Test
    fun leavingPairingTabCancelsInFlightLoadWithoutStaleLeak() {
        val gate = CompletableDeferred<Result<ChannelPairingsOverview>>()
        val fake = FakeWorkspace { gate.await() }
        val vm = viewModelFor(fake)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(Modifier.fillMaxSize(), color = AgentFlowTokens.colors.bg) {
                    ConnectionBrowser(
                        host = host("mac-1", "Mac Studio"),
                        workspace = vm,
                        projects = emptyList(),
                        bots = emptyList(),
                        pair = {},
                        devices = {},
                        close = {},
                        modifier = Modifier.fillMaxSize(),
                        initialTab = "페어링",
                    )
                }
            }
        }
        compose.waitForIdle()
        compose.onNodeWithTag("channel-pairings-loading").assertExists()

        compose.onNodeWithText("탐색").performClick()
        compose.waitForIdle()

        compose.runOnIdle {
            gate.complete(
                Result.success(
                    ChannelPairingsOverview(
                        pending = listOf(
                            ChannelPairingItem(
                                kind = ChannelPairingKind.MATRIX,
                                status = ChannelPairingStatus.PENDING,
                                scopes = listOf(ChannelPairingScope.BOARD_READ),
                                allowedProjectCount = 0,
                            ),
                        ),
                    ),
                ),
            )
        }
        compose.waitForIdle()

        compose.onNodeWithText("Matrix").assertDoesNotExist()
        compose.onNodeWithTag("channel-pairing-pending-0").assertDoesNotExist()
        compose.onNodeWithText("연결 탐색").assertExists()
        assertEquals(0, fake.editCalls)
    }
}
