package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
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
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelPairingItem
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
    fun pairingTabRendersReadOnlyChannelPairingsWithoutOpeningDeviceQrOrWriting() {
        val sample = ChannelPairingsOverview(
            pending = listOf(
                ChannelPairingItem(
                    providerLabel = "Telegram",
                    displayLabel = "운영팀 텔레그램",
                    scopeLabels = listOf("보드 조회", "승인 처리"),
                    projectScopeLabel = "허용 프로젝트 2개",
                    expiresAtEpochMs = 1780301700000L,
                ),
            ),
            connected = listOf(
                ChannelPairingItem(
                    providerLabel = "Slack",
                    displayLabel = "민수 (운영 채널)",
                    scopeLabels = listOf("보드 조회", "작업 요청"),
                    projectScopeLabel = "모든 프로젝트",
                    isOwner = true,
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
        compose.onNodeWithText("운영팀 텔레그램").assertExists()
        compose.onNodeWithText("Telegram · 허용 프로젝트 2개").assertExists()

        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairing-connected-0"))
        compose.onNodeWithText("연결된 채널 · 1").assertExists()
        compose.onNodeWithText("민수 (운영 채널)").assertExists()
        compose.onNodeWithText("소유자 연결").assertExists()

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
            "기기 연결이 만료되었습니다. 설정에서 이 기기를 다시 연결하세요.",
            channelPairingErrorMessage(UnauthorizedSessionException()),
        )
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

        compose.runOnIdle { gate.complete(Result.failure(IOException("연결이 끊겼습니다. token=cds_secret_leak"))) }
        compose.waitForIdle()

        compose.onNodeWithTag("channel-pairings-error").assertExists()
        compose.onNodeWithText("cds_secret_leak", substring = true).assertDoesNotExist()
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
                                providerLabel = "Slack",
                                displayLabel = "Host A 전용 채널",
                                scopeLabels = listOf("보드 조회"),
                                projectScopeLabel = "모든 프로젝트",
                            ),
                        ),
                    ),
                ),
            )
        }
        compose.waitForIdle()
        compose.onNodeWithText("Host A 전용 채널").assertDoesNotExist()
        compose.onNodeWithTag("channel-pairings-loading").assertExists()

        compose.runOnIdle {
            gateB.complete(
                Result.success(
                    ChannelPairingsOverview(
                        connected = listOf(
                            ChannelPairingItem(
                                providerLabel = "Telegram",
                                displayLabel = "Host B 운영 채널",
                                scopeLabels = listOf("보드 조회"),
                                projectScopeLabel = "모든 프로젝트",
                            ),
                        ),
                    ),
                ),
            )
        }
        compose.waitForIdle()

        compose.onNodeWithText("Host A 전용 채널").assertDoesNotExist()
        compose.onNode(hasScrollToIndexAction())
            .performScrollToNode(hasTestTag("channel-pairing-connected-0"))
        compose.onNodeWithText("Host B 운영 채널").assertExists()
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
                                providerLabel = "Discord",
                                displayLabel = "취소된 요청 채널",
                                scopeLabels = listOf("보드 조회"),
                                projectScopeLabel = "모든 프로젝트",
                            ),
                        ),
                    ),
                ),
            )
        }
        compose.waitForIdle()

        compose.onNodeWithText("취소된 요청 채널").assertDoesNotExist()
        compose.onNodeWithText("연결 탐색").assertExists()
        assertEquals(0, fake.editCalls)
    }
}
