package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AndroidAppUpdateInfo
import com.agentflow.mobile.core.model.BrokenCliExecutable
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProviderCliLastUpdate
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.ServerUpdatePhase
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UpdatesRepository
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DevicePrefsState
import org.robolectric.RuntimeEnvironment
import com.agentflow.mobile.ui.screens.SettingsScreen
import com.agentflow.mobile.viewmodel.UpdatesViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class UpdatesSettingsViewModelAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun hostProfile(scope: String = "mobile:standard") = HostProfile(
        id = "h1",
        displayName = "studio-mac",
        baseUrl = "https://studio-mac.tail.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        scope = scope,
        pairedAtEpochMs = 1000L,
    )

    private class FakeHostRepo(initial: HostProfile?) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOfNotNull(initial))
        override val activeProfile = MutableStateFlow(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = requireNotNull(activeProfile.value)
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(requireNotNull(activeProfile.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private class FakeUpdatesRepo(
        var overviewResult: () -> Result<HostUpdatesOverview>,
        var installResult: () -> Result<ServerDeskUpdateStatus> = {
            Result.failure(
                UpdateActionException(
                    kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                    code = "capability_unavailable",
                    httpStatus = 503,
                    capability = "app.self_update",
                    message = "서버에서 원격 업데이트 기능(app.self_update)이 비활성화되어 있습니다 (HTTP 503).",
                ),
            )
        },
        var restartResult: () -> Result<ServerDeskUpdateStatus> = { installResult() },
        var rollbackResult: () -> Result<ServerDeskUpdateStatus> = { installResult() },
        var cliTriggerResult: (CliProviderId) -> Result<ProviderCliToolStatus> = {
            Result.failure(
                UpdateActionException(
                    kind = UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE,
                    code = "forbidden",
                    httpStatus = 403,
                    message = UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo,
                ),
            )
        },
    ) : UpdatesRepository {
        var loadCalls = 0
        var refreshCalls = 0
        var serverInstallCalls = 0
        var serverRestartCalls = 0
        var serverRollbackCalls = 0
        val cliTriggerCalls = mutableListOf<CliProviderId>()

        override suspend fun loadOverview(refresh: Boolean): Result<HostUpdatesOverview> {
            loadCalls += 1
            if (refresh) refreshCalls += 1
            return overviewResult()
        }

        override suspend fun installServerUpdate(version: String?, restart: Boolean?): Result<ServerDeskUpdateStatus> {
            serverInstallCalls += 1
            return installResult()
        }

        override suspend fun restartServerUpdate(): Result<ServerDeskUpdateStatus> {
            serverRestartCalls += 1
            return restartResult()
        }

        override suspend fun rollbackServerUpdate(): Result<ServerDeskUpdateStatus> {
            serverRollbackCalls += 1
            return rollbackResult()
        }

        override suspend fun triggerProviderCliUpdate(provider: CliProviderId): Result<ProviderCliToolStatus> {
            cliTriggerCalls += provider
            return cliTriggerResult(provider)
        }
    }

    private class FakeWorkspace : Workspace {
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = Result.success("ok")
    }

    private fun sampleOverview(
        claudeAccess: RemoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
        serverBlock: UpdateRemoteBlockReason? = null,
    ) = HostUpdatesOverview(
        serverUpdate = ServerDeskUpdateStatus(
            currentVersion = "0.9.1",
            latestVersion = "0.9.2",
            updateAvailable = true,
            phase = ServerUpdatePhase.IDLE,
            remoteInstallBlockedReason = serverBlock,
        ),
        providerCliTools = persistentListOf(
            ProviderCliToolStatus(
                provider = CliProviderId.CLAUDE,
                installState = CliInstallState.READY,
                installed = true,
                currentVersion = "1.0.21",
                remoteUpdateAccess = claudeAccess,
            ),
            ProviderCliToolStatus(
                provider = CliProviderId.CODEX,
                installState = CliInstallState.READY,
                installed = true,
                currentVersion = "0.44.0",
                remoteUpdateAccess = RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED,
            ),
            ProviderCliToolStatus(
                provider = CliProviderId.AGY,
                installState = CliInstallState.MISSING,
                installed = false,
                currentVersion = null,
                remoteUpdateAccess = RemoteUpdateAccess.CAPABILITY_UNAVAILABLE,
            ),
        ),
    )

    @Test
    fun distinguishesAppServerAndThreeCliVersionsAndSeparatesCheckFromInstall() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        val updatesRepo = FakeUpdatesRepo(overviewResult = { Result.success(sampleOverview()) })
        val vm = UpdatesViewModel(
            updatesRepository = updatesRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        vm.refreshCheck()
        advanceUntilIdle()

        val state = vm.state.value
        assertEquals("0.7.12", state.androidApp.installedVersion)
        assertFalse(state.androidApp.remoteInstallSupported)
        assertEquals("0.9.1", state.overview.serverUpdate?.currentVersion)
        assertEquals("0.9.2", state.overview.serverUpdate?.latestVersion)
        assertEquals("1.0.21", state.overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }.currentVersion)
        assertEquals("0.44.0", state.overview.providerCliTools.first { it.provider == CliProviderId.CODEX }.currentVersion)
        assertNull(state.overview.providerCliTools.first { it.provider == CliProviderId.AGY }.currentVersion)
        assertEquals(2, updatesRepo.loadCalls)
        assertEquals(1, updatesRepo.refreshCalls)
        assertEquals(0, updatesRepo.serverInstallCalls)
        assertEquals(0, updatesRepo.serverRestartCalls)
        assertEquals(0, updatesRepo.serverRollbackCalls)
        assertTrue(updatesRepo.cliTriggerCalls.isEmpty())
    }

    @Test
    fun unauthorized403And503LatchBlockAndPreventRetrySideEffectsWhilePreservingVersions() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        val updatesRepo = FakeUpdatesRepo(overviewResult = { Result.success(sampleOverview(claudeAccess = RemoteUpdateAccess.AVAILABLE)) })
        val vm = UpdatesViewModel(
            updatesRepository = updatesRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
        )

        vm.load()
        advanceUntilIdle()

        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(1, updatesRepo.serverInstallCalls)
        assertEquals("0.9.1", vm.state.value.overview.serverUpdate?.currentVersion)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        vm.requestServerInstall()
        vm.requestServerRestart()
        vm.requestServerRollback()
        advanceUntilIdle()
        assertEquals(1, updatesRepo.serverInstallCalls)
        assertEquals(0, updatesRepo.serverRestartCalls)
        assertEquals(0, updatesRepo.serverRollbackCalls)

        vm.requestProviderCliUpdate(CliProviderId.CLAUDE)
        advanceUntilIdle()
        assertEquals(listOf(CliProviderId.CLAUDE), updatesRepo.cliTriggerCalls)
        val claudeAfter = vm.state.value.overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertEquals("1.0.21", claudeAfter.currentVersion)
        assertEquals(RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED, claudeAfter.remoteUpdateAccess)

        vm.requestProviderCliUpdate(CliProviderId.CLAUDE)
        vm.requestProviderCliUpdate(CliProviderId.CODEX)
        vm.requestProviderCliUpdate(CliProviderId.AGY)
        advanceUntilIdle()
        assertEquals(1, updatesRepo.cliTriggerCalls.size)
    }

    @Test
    fun readOnlyRevoked401AndOfflineProduceZeroMutationSideEffects() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:readonly"))
        val expiry = SessionExpiry()
        val updatesRepo = FakeUpdatesRepo(overviewResult = { Result.success(sampleOverview()) })
        val vm = UpdatesViewModel(
            updatesRepository = updatesRepo,
            hostRepository = hostRepo,
            sessionExpiry = expiry,
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
        )

        vm.requestServerInstall()
        vm.requestServerRestart()
        vm.requestServerRollback()
        vm.requestProviderCliUpdate(CliProviderId.CLAUDE)
        advanceUntilIdle()
        assertEquals(0, updatesRepo.serverInstallCalls)
        assertEquals(0, updatesRepo.serverRestartCalls)
        assertEquals(0, updatesRepo.serverRollbackCalls)
        assertTrue(updatesRepo.cliTriggerCalls.isEmpty())
        assertEquals(UpdateRemoteBlockReason.READ_ONLY_SCOPE, vm.state.value.lastBlockedReason)

        hostRepo.activeProfile.value = hostProfile("mobile:standard")
        updatesRepo.overviewResult = { Result.failure(UnauthorizedSessionException()) }
        vm.load()
        advanceUntilIdle()
        assertTrue(vm.state.value.authExpired)
        assertTrue(expiry.isExpired(requireNotNull(hostRepo.activeProfile.value)))
        val loadsAtExpiry = updatesRepo.loadCalls
        vm.load()
        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(loadsAtExpiry, updatesRepo.loadCalls)
        assertEquals(0, updatesRepo.serverInstallCalls)

        hostRepo.activeProfile.value = null
        vm.resetForConnectionChange()
        vm.load()
        vm.requestProviderCliUpdate(CliProviderId.CLAUDE)
        advanceUntilIdle()
        assertEquals(loadsAtExpiry, updatesRepo.loadCalls)
        assertEquals(UpdateRemoteBlockReason.OFFLINE, vm.state.value.lastBlockedReason)
        assertEquals("0.7.12", vm.state.value.androidApp.installedVersion)
    }

    @Test
    fun failedServerAndCliUpdatesKeepExistingRunnableVersions() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        val updatesRepo = FakeUpdatesRepo(
            overviewResult = { Result.success(sampleOverview(claudeAccess = RemoteUpdateAccess.AVAILABLE)) },
            installResult = {
                Result.success(
                    ServerDeskUpdateStatus(
                        currentVersion = "0.9.1",
                        targetVersion = "0.9.2",
                        phase = ServerUpdatePhase.FAILED,
                        installError = "검증 해시 불일치",
                    ),
                )
            },
            cliTriggerResult = {
                Result.success(
                    ProviderCliToolStatus(
                        provider = CliProviderId.CLAUDE,
                        installed = true,
                        currentVersion = "1.0.21",
                        remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                        lastUpdate = ProviderCliLastUpdate(
                            startedAt = "2026-12-13T00:00:00Z",
                            finishedAt = "2026-12-13T00:01:00Z",
                            outcome = CliUpdateOutcome.FAILED,
                            beforeVersion = "1.0.21",
                            afterVersion = null,
                            exitCode = 1,
                            detail = "checksum error",
                        ),
                    ),
                )
            },
        )
        val vm = UpdatesViewModel(
            updatesRepository = updatesRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
        )

        vm.load()
        advanceUntilIdle()

        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals("0.9.1", vm.state.value.overview.serverUpdate?.preservedVersionAfterFailure)
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("0.9.1"))

        vm.requestProviderCliUpdate(CliProviderId.CLAUDE)
        advanceUntilIdle()
        val claude = vm.state.value.overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertEquals("1.0.21", claude.preservedVersionAfterFailure)
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("1.0.21"))
    }

    @Test
    fun settingsDevicesAndDiagnosticsRenderDistinctAppServerAndCliStates() {
        var refreshClicks = 0
        val uiState = UpdatesUiState(
            androidApp = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
            activeScope = "mobile:standard",
            overview = HostUpdatesOverview(
                serverUpdate = ServerDeskUpdateStatus(
                    currentVersion = "0.9.1",
                    latestVersion = "0.9.2",
                    updateAvailable = true,
                    phase = ServerUpdatePhase.FAILED,
                    targetVersion = "0.9.2",
                    installError = "서명 검증 실패",
                    remoteInstallBlockedReason = UpdateRemoteBlockReason.CAPABILITY_DISABLED,
                ),
                providerCliTools = persistentListOf(
                    ProviderCliToolStatus(
                        provider = CliProviderId.CLAUDE,
                        installState = CliInstallState.READY,
                        installed = true,
                        currentVersion = "1.0.21",
                        lastUpdate = ProviderCliLastUpdate(
                            startedAt = "2026-12-13T00:00:00Z",
                            finishedAt = "2026-12-13T00:01:00Z",
                            outcome = CliUpdateOutcome.FAILED,
                            beforeVersion = "1.0.21",
                            afterVersion = null,
                            exitCode = 1,
                            detail = "exit status 1",
                        ),
                        remoteUpdateAccess = RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED,
                    ),
                    ProviderCliToolStatus(
                        provider = CliProviderId.CODEX,
                        installState = CliInstallState.BROKEN,
                        installed = false,
                        brokenExecutables = persistentListOf(
                            BrokenCliExecutable(
                                path = "/usr/local/bin/codex",
                                code = "dangling_link",
                                reason = "없는 파일을 가리킵니다",
                                target = "/opt/missing/codex",
                            ),
                        ),
                        remoteUpdateAccess = RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED,
                    ),
                    ProviderCliToolStatus(
                        provider = CliProviderId.AGY,
                        installState = CliInstallState.MISSING,
                        installed = false,
                        remoteUpdateAccess = RemoteUpdateAccess.CAPABILITY_UNAVAILABLE,
                    ),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                SettingsScreen(
                    host = hostProfile("mobile:standard"),
                    serverVersion = "0.9.1",
                    reachable = true,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication())),
                    onOpenScope = {},
                    onOpenUsage = {},
                    onOpenIncidents = {},
                    onOpenReference = {},
                    onOpenPairing = {},
                    onSignOut = {},
                    devices = Loadable.Idle,
                    nowMs = 1_700_000_000_000L,
                    onLoadDevices = {},
                    onRevokeCurrentDevice = {},
                    onRegisterBiometric = {},
                    onBack = {},
                    updatesState = uiState,
                    onRefreshUpdates = { refreshClicks += 1 },
                )
            }
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-android-app-card"))
        composeRule.onNodeWithTag("update-android-app-card").assertIsDisplayed()
        composeRule.onNodeWithText("스토어 관리").assertIsDisplayed()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-server-card"))
        composeRule.onNodeWithTag("update-server-card").assertIsDisplayed()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-server-preserved-version"))
        composeRule.onNodeWithText("기존 버전 유지: 0.9.1").assertIsDisplayed()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-server-remote-blocked"))
        composeRule.onNodeWithTag("update-server-remote-blocked").assertIsDisplayed()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-refresh-check-btn"))
        composeRule.onNodeWithTag("update-refresh-check-btn").performClick()
        assertEquals(1, refreshClicks)

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-card-claude"))
        composeRule.onNodeWithTag("update-cli-card-claude").assertIsDisplayed()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-preserved-claude"))
        composeRule.onNodeWithText("기존 버전 유지: 1.0.21").assertIsDisplayed()
        assertTrue(composeRule.onAllNodesWithTag("update-cli-trigger-claude").fetchSemanticsNodes().isEmpty())

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-card-codex"))
        composeRule.onNodeWithTag("update-cli-card-codex").assertIsDisplayed()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-broken-codex"))
        composeRule.onNodeWithText("깨진 설치").assertIsDisplayed()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-card-agy"))
        composeRule.onNodeWithTag("update-cli-card-agy").assertIsDisplayed()
        composeRule.onNodeWithText("기능 비활성화 · 503").assertIsDisplayed()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("문제 해결 정보"))
        composeRule.onNodeWithText("문제 해결 정보").performClick()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Android 앱 (스토어)"))
        composeRule.onNodeWithText("Android 앱 (스토어)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("0.9.1 · 설치 실패 (기존 버전 유지)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("원격 CLI").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Claude 1.0.21 (실패·기존 유지) · Codex 깨진 설치 · Antigravity 미설치").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("원격 설치 경계").performScrollTo().assertIsDisplayed()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("앱 정보"))
        composeRule.onNodeWithText("앱 정보").performClick()
        composeRule.onNodeWithText("AgentFlow Mobile 0.7.12").assertIsDisplayed()
        composeRule.onNodeWithText("원격 Desk 서버").assertIsDisplayed()
        composeRule.onNodeWithText("원격 서버 CLI").assertIsDisplayed()
    }
}
