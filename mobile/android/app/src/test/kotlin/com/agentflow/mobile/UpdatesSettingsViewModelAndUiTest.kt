package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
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
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AndroidAppUpdateInfo
import com.agentflow.mobile.core.model.BrokenCliExecutable
import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderCliLastUpdate
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.ServerUpdatePhase
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UpdatesRepository
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DevicePrefsState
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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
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
                    reason = "disabled",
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
        appSelfUpdateCap: CapabilityDecision = CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "disabled"),
        cliUpdateCap: CapabilityDecision = CapabilityDecision(CapabilityAvailability.AVAILABLE),
        claudeAccess: RemoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
        hostMode: String? = "normal",
        estopActive: Boolean? = false,
        serverBlock: UpdateRemoteBlockReason? = null,
        capabilitiesError: String? = null,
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
                remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
            ),
            ProviderCliToolStatus(
                provider = CliProviderId.AGY,
                installState = CliInstallState.MISSING,
                installed = false,
                currentVersion = null,
                remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
            ),
        ),
        appSelfUpdateCapability = appSelfUpdateCap,
        providersCliUpdateCapability = cliUpdateCap,
        capabilitiesError = capabilitiesError,
        hostMode = hostMode,
        estopActive = estopActive,
    )

    @Test
    fun previouslyAvailableThenCapabilityUnavailableThenSnapshotFailureBlocksRetryPostZeroCalls() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        var nextOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
        )
        val updatesRepo = FakeUpdatesRepo(overviewResult = { Result.success(nextOverview) })
        val vm = UpdatesViewModel(
            updatesRepository = updatesRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
        )

        vm.load()
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)
        assertEquals(CapabilityAvailability.AVAILABLE, vm.state.value.overview.appSelfUpdateCapability.availability)

        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(1, updatesRepo.serverInstallCalls)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)
        assertEquals(CapabilityAvailability.UNAVAILABLE, vm.state.value.overview.appSelfUpdateCapability.availability)

        nextOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
            cliUpdateCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
            capabilitiesError = "snapshot failed",
            hostMode = null,
            estopActive = null,
        )
        vm.refreshCheck()
        advanceUntilIdle()
        assertEquals(CapabilityAvailability.UNKNOWN, vm.state.value.overview.appSelfUpdateCapability.availability)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)
        assertNull(vm.state.value.lastActionMessage)
        assertNotNull(vm.state.value.lastActionError)

        vm.requestServerInstall()
        vm.requestServerRestart()
        vm.requestServerRollback()
        advanceUntilIdle()
        assertEquals(1, updatesRepo.serverInstallCalls)
        assertEquals(0, updatesRepo.serverRestartCalls)
        assertEquals(0, updatesRepo.serverRollbackCalls)

        nextOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            cliUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            capabilitiesError = null,
            hostMode = "normal",
            estopActive = false,
        )
        vm.refreshCheck()
        advanceUntilIdle()
        assertEquals(CapabilityAvailability.AVAILABLE, vm.state.value.overview.appSelfUpdateCapability.availability)
        assertNull(vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)
    }

    @Test
    fun serverFailureWithBlankCurrentVersionSeparatesObservedFromPreservedConfirmation() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        val updatesRepo = FakeUpdatesRepo(
            overviewResult = {
                Result.success(
                    sampleOverview(appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE)),
                )
            },
            installResult = {
                Result.success(
                    ServerDeskUpdateStatus(
                        currentVersion = "",
                        targetVersion = "0.9.2",
                        phase = ServerUpdatePhase.FAILED,
                        installError = "검증 실패",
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
        assertEquals("0.9.1", vm.state.value.overview.serverUpdate?.currentVersion)

        vm.requestServerInstall()
        advanceUntilIdle()
        val server = vm.state.value.overview.serverUpdate
        assertNotNull(server)
        assertEquals("", server?.currentVersion)
        assertEquals("0.9.1", server?.previousObservedVersion)
        assertNull(server?.preservedVersionAfterFailure)
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("유지 미확인"))
        assertFalse(vm.state.value.lastActionError.orEmpty().contains("기존 버전 0.9.1 유지"))
    }

    @Test
    fun initialSetupFailureWithoutPriorGoodObservationOmitsCachedLabelAndPreservesReadOnlyWithCliError() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:readonly"))
        val initialFailureOverview = HostUpdatesOverview(
            serverUpdate = ServerDeskUpdateStatus(
                currentVersion = "0.9.1",
                remoteInstallBlockedReason = UpdateRemoteBlockReason.READ_ONLY_SCOPE,
            ),
            setupError = "CLI 진단 실패",
            setupCached = false,
            appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "disabled"),
            providersCliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            providerCliTools = persistentListOf(
                ProviderCliToolStatus(
                    provider = CliProviderId.CLAUDE,
                    installState = CliInstallState.UNKNOWN,
                    installed = false,
                    remoteUpdateAccess = RemoteUpdateAccess.READ_ONLY_BLOCKED,
                    probeError = "CLI 조회 시간 초과",
                ),
                ProviderCliToolStatus(
                    provider = CliProviderId.CODEX,
                    installState = CliInstallState.UNKNOWN,
                    installed = false,
                    remoteUpdateAccess = RemoteUpdateAccess.READ_ONLY_BLOCKED,
                ),
                ProviderCliToolStatus(
                    provider = CliProviderId.AGY,
                    installState = CliInstallState.UNKNOWN,
                    installed = false,
                    remoteUpdateAccess = RemoteUpdateAccess.READ_ONLY_BLOCKED,
                ),
            ),
        )
        val updatesRepo = FakeUpdatesRepo(overviewResult = { Result.success(initialFailureOverview) })
        val vm = UpdatesViewModel(
            updatesRepository = updatesRepo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 25),
        )

        vm.load()
        advanceUntilIdle()

        val overview = vm.state.value.overview
        assertFalse(overview.setupCached)
        val cliSummary = UpdateAccessPolicy.cliDiagnosticsSummary(
            tools = overview.providerCliTools,
            setupError = overview.setupError,
            setupCached = overview.setupCached,
        )
        assertTrue(cliSummary.contains("진단 실패"))
        assertFalse(cliSummary.contains("(캐시)"))
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("CLI 진단 실패"))
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("CLI 조회 시간 초과"))

        val boundary = UpdateAccessPolicy.remoteInstallBoundarySummary("mobile:readonly", overview)
        assertTrue(boundary.contains("보기만 권한"))
        assertTrue(boundary.contains("CLI 조회 오류"))
    }

    @Test
    fun mobileCli403AndSetupTransitionToBrokenClearsCurrentVersionAndNeverClaimsPreserved() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        var setupBroken = false
        val updatesRepo = FakeUpdatesRepo(
            overviewResult = {
                if (!setupBroken) {
                    Result.success(sampleOverview())
                } else {
                    Result.success(
                        sampleOverview().copy(
                            providerCliTools = persistentListOf(
                                ProviderCliToolStatus(
                                    provider = CliProviderId.CLAUDE,
                                    installState = CliInstallState.BROKEN,
                                    installed = false,
                                    currentVersion = null,
                                    brokenExecutables = persistentListOf(
                                        BrokenCliExecutable(
                                            path = "/opt/homebrew/bin/claude",
                                            code = "dangling_link",
                                            reason = "없는 파일을 가리킵니다",
                                        ),
                                    ),
                                    remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                                ),
                                ProviderCliToolStatus(
                                    provider = CliProviderId.CODEX,
                                    installState = CliInstallState.MISSING,
                                    installed = false,
                                    currentVersion = null,
                                    remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                                ),
                                ProviderCliToolStatus(
                                    provider = CliProviderId.AGY,
                                    installState = CliInstallState.MISSING,
                                    installed = false,
                                    currentVersion = null,
                                    remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                                ),
                            ),
                        ),
                    )
                }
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
        val claudeBefore = vm.state.value.overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertTrue(claudeBefore.isCurrentlyRunnable)
        assertEquals("1.0.21", claudeBefore.currentVersion)

        setupBroken = true
        vm.refreshCheck()
        advanceUntilIdle()
        val claudeAfter = vm.state.value.overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertFalse(claudeAfter.installed)
        assertFalse(claudeAfter.isCurrentlyRunnable)
        assertEquals(CliInstallState.BROKEN, claudeAfter.installState)
        assertNull(claudeAfter.currentVersion)
        assertEquals("1.0.21", claudeAfter.previousObservedVersion)
        assertNull(claudeAfter.preservedVersionAfterFailure)

        val codexAfter = vm.state.value.overview.providerCliTools.first { it.provider == CliProviderId.CODEX }
        assertFalse(codexAfter.installed)
        assertEquals(CliInstallState.MISSING, codexAfter.installState)
        assertNull(codexAfter.currentVersion)
        assertEquals("0.44.0", codexAfter.previousObservedVersion)
    }

    @Test
    fun offlineAndPartialRefreshKeepCachedDataAndSurfaceErrorsWithoutSuccessMessage() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        var mode = "ok"
        val updatesRepo = FakeUpdatesRepo(
            overviewResult = {
                when (mode) {
                    "ok" -> Result.success(sampleOverview())
                    "offline" -> Result.failure(
                        UpdateActionException(
                            kind = UpdateActionFailureKind.OFFLINE,
                            code = "network_error",
                            message = "호스트에 연결하지 못했습니다. 네트워크 상태를 확인한 뒤 다시 시도해 주세요.",
                        ),
                    )
                    else -> Result.success(
                        sampleOverview().copy(
                            serverUpdate = null,
                            serverUpdateError = "서버 업데이트 응답 시간 초과",
                        ),
                    )
                }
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
        assertEquals("0.9.1", vm.state.value.overview.serverUpdate?.currentVersion)

        mode = "offline"
        vm.refreshCheck()
        advanceUntilIdle()
        assertNull(vm.state.value.lastActionMessage)
        assertNotNull(vm.state.value.lastActionError)
        assertEquals("0.9.1", vm.state.value.overview.serverUpdate?.currentVersion)
        assertTrue(vm.state.value.overview.serverUpdateCached)
        assertNotNull(vm.state.value.overview.serverUpdateError)
        assertTrue(vm.state.value.overview.setupCached)
        assertNotNull(vm.state.value.overview.setupError)
        assertEquals(CapabilityAvailability.UNKNOWN, vm.state.value.overview.appSelfUpdateCapability.availability)

        mode = "partial"
        vm.refreshCheck()
        advanceUntilIdle()
        assertNull(vm.state.value.lastActionMessage)
        assertEquals("서버 업데이트 응답 시간 초과", vm.state.value.lastActionError)
        assertEquals("0.9.1", vm.state.value.overview.serverUpdate?.currentVersion)
        assertTrue(vm.state.value.overview.serverUpdateCached)
        assertEquals("서버 업데이트 응답 시간 초과", vm.state.value.overview.serverUpdateError)
        assertFalse(vm.state.value.overview.setupCached)

        mode = "ok"
        vm.refreshCheck()
        advanceUntilIdle()
        assertEquals("서버와 CLI 업데이트 상태를 다시 확인했습니다", vm.state.value.lastActionMessage)
        assertNull(vm.state.value.lastActionError)
        assertFalse(vm.state.value.overview.serverUpdateCached)
        assertNull(vm.state.value.overview.serverUpdateError)
    }

    @Test
    fun unknownCapabilityFailClosesAndTransientBlockClearsOnServerConfirmationWhilePermanentStays() = runTest {
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard"))
        var currentOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
            cliUpdateCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
        )
        var installError: UpdateActionException? = null
        val updatesRepo = FakeUpdatesRepo(
            overviewResult = { Result.success(currentOverview) },
            installResult = {
                installError?.let { Result.failure(it) }
                    ?: Result.success(ServerDeskUpdateStatus(currentVersion = "0.9.1", phase = ServerUpdatePhase.INSTALLING))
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
        assertEquals(0, updatesRepo.serverInstallCalls)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_UNKNOWN, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        currentOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            hostMode = "normal",
            estopActive = false,
        )
        vm.load()
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        installError = UpdateActionException(
            kind = UpdateActionFailureKind.HOST_BOOT_HOLD,
            code = "host_boot_hold",
            httpStatus = 409,
            message = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다.",
        )
        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(1, updatesRepo.serverInstallCalls)
        assertEquals(UpdateRemoteBlockReason.HOST_BOOT_HOLD, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(1, updatesRepo.serverInstallCalls)

        currentOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            hostMode = "normal",
            estopActive = false,
        )
        vm.refreshCheck()
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        installError = UpdateActionException(
            kind = UpdateActionFailureKind.ESTOP_ACTIVE,
            code = "estop_active",
            httpStatus = 403,
            message = "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다.",
        )
        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(UpdateRemoteBlockReason.ESTOP_ACTIVE, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        currentOverview = sampleOverview(
            appSelfUpdateCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            hostMode = "normal",
            estopActive = false,
        )
        vm.refreshCheck()
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)

        hostRepo.activeProfile.value = hostProfile("mobile:readonly")
        vm.refreshCheck()
        advanceUntilIdle()
        assertEquals(UpdateRemoteBlockReason.READ_ONLY_SCOPE, vm.state.value.overview.serverUpdate?.remoteInstallBlockedReason)
        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(2, updatesRepo.serverInstallCalls)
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
    fun settingsDevicesAndDiagnosticsRenderCachedErrorBrokenUnpreservedAndConsistentCapabilities() {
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
                serverUpdateError = "네트워크 응답 시간 초과",
                serverUpdateCached = true,
                appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "disabled"),
                providersCliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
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
                        remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                    ),
                    ProviderCliToolStatus(
                        provider = CliProviderId.CODEX,
                        installState = CliInstallState.BROKEN,
                        installed = false,
                        currentVersion = null,
                        previousObservedVersion = "0.44.0",
                        lastUpdate = ProviderCliLastUpdate(
                            startedAt = "2026-12-13T00:00:00Z",
                            finishedAt = "2026-12-13T00:01:00Z",
                            outcome = CliUpdateOutcome.FAILED,
                            beforeVersion = "0.44.0",
                            afterVersion = null,
                            exitCode = 1,
                            detail = "broken after update",
                        ),
                        brokenExecutables = persistentListOf(
                            BrokenCliExecutable(
                                path = "/usr/local/bin/codex",
                                code = "dangling_link",
                                reason = "없는 파일을 가리킵니다",
                                target = "/opt/missing/codex",
                            ),
                        ),
                        remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                    ),
                    ProviderCliToolStatus(
                        provider = CliProviderId.AGY,
                        installState = CliInstallState.UNKNOWN,
                        installed = false,
                        currentVersion = null,
                        remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                        probeError = "CLI 조회 시간 초과",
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
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-server-load-error"))
        composeRule.onNodeWithText("최신 서버 업데이트 확인 실패 (마지막 정상 관측 표시 중)").assertIsDisplayed()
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
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-unpreserved-codex"))
        composeRule.onNodeWithText("업데이트 실패 · 현재 실행 불가").assertIsDisplayed()
        assertTrue(composeRule.onAllNodesWithText("기존 버전 유지: 0.44.0").fetchSemanticsNodes().isEmpty())
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-broken-codex"))
        composeRule.onNodeWithText("깨진 설치").assertIsDisplayed()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-card-agy"))
        composeRule.onNodeWithTag("update-cli-card-agy").assertIsDisplayed()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-cli-probe-error-agy"))
        composeRule.onNodeWithText("CLI 조회 시간 초과").assertIsDisplayed()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("문제 해결 정보"))
        composeRule.onNodeWithText("문제 해결 정보").performClick()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Android 앱 (스토어)"))
        composeRule.onNodeWithText("Android 앱 (스토어)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("0.9.1 · 설치 실패 (기존 버전 유지) · 최신 확인 실패 (캐시)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Claude 1.0.21 (실패·기존 유지) · Codex 깨진 설치 · Antigravity 확인 불가").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("서버 기능 비활성 · CLI 서버 거절 (HTTP 403)").performScrollTo().assertIsDisplayed()
    }
}
