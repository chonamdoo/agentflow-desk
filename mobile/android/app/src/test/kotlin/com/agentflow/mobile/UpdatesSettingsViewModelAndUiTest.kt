package com.agentflow.mobile

import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AndroidAppUpdateInfo
import com.agentflow.mobile.core.model.BrokenCliExecutable
import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliPostUpdateCheckStatus
import com.agentflow.mobile.core.model.CliUpdateCheckStatus
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairedDevice
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderCliAutoUpdateReadOnly
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ProviderCliHealthyCache
import com.agentflow.mobile.core.model.ProviderCliLastUpdate
import com.agentflow.mobile.core.model.ProviderCliPostUpdateCheckSummary
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.ServerHealthyCache
import com.agentflow.mobile.core.model.ServerInstallSource
import com.agentflow.mobile.core.model.ServerInstalledVersion
import com.agentflow.mobile.core.model.ServerUpdateMode
import com.agentflow.mobile.core.model.ServerUpdatePhase
import com.agentflow.mobile.core.model.SystemCliToolStatus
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
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UpdatesRepository
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.shellUiState
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.ReadAloudScope
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.ShellScreen
import com.agentflow.mobile.ui.screens.ConnectionBrowser
import com.agentflow.mobile.ui.screens.ProjectDrawer
import com.agentflow.mobile.ui.screens.SettingsScreen
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import com.agentflow.mobile.viewmodel.UpdatesViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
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

    private fun hostProfile(
        scope: String = "mobile:standard",
        id: String = "host-1",
        pairedAtEpochMs: Long = 100L,
    ) = HostProfile(
        id = id,
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = scope,
        isActive = true,
        pairedAtEpochMs = pairedAtEpochMs,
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

    private class FakeUpdatesRepo : UpdatesRepository {
        var overviewQueue: ArrayDeque<Result<HostUpdatesOverview>> = ArrayDeque()
        var overviewResult: Result<HostUpdatesOverview> = Result.success(HostUpdatesOverview())
        var installResult: Result<ServerDeskUpdateStatus> = Result.failure(
            UpdateActionException(
                kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                code = "capability_unavailable",
                httpStatus = 503,
                capability = "app.self_update",
                reason = "disabled",
                message = "disabled",
            ),
        )
        var restartResult: Result<ServerDeskUpdateStatus> = Result.failure(
            UpdateActionException(
                kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                code = "capability_unavailable",
                httpStatus = 503,
                capability = "app.self_update",
                reason = "disabled",
                message = "disabled",
            ),
        )
        var rollbackResult: Result<ServerDeskUpdateStatus> = Result.failure(
            UpdateActionException(
                kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                code = "capability_unavailable",
                httpStatus = 503,
                capability = "app.self_update",
                reason = "disabled",
                message = "disabled",
            ),
        )
        var providerUpdateResult: Result<ProviderCliToolStatus> = Result.failure(
            UpdateActionException(
                kind = UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE,
                code = "forbidden",
                httpStatus = 403,
                message = UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo,
            ),
        )
        var installGate: CompletableDeferred<Unit>? = null
        var providerUpdateGate: CompletableDeferred<Unit>? = null
        var loadCalls = 0
        var installCalls = 0
        var restartCalls = 0
        var rollbackCalls = 0
        var providerUpdateCalls = 0

        override suspend fun loadOverview(refresh: Boolean): Result<HostUpdatesOverview> {
            loadCalls += 1
            return if (overviewQueue.isNotEmpty()) overviewQueue.removeFirst() else overviewResult
        }

        override suspend fun installServerUpdate(version: String?, restart: Boolean?): Result<ServerDeskUpdateStatus> {
            installCalls += 1
            installGate?.await()
            return installResult
        }

        override suspend fun restartServerUpdate(): Result<ServerDeskUpdateStatus> {
            restartCalls += 1
            return restartResult
        }

        override suspend fun rollbackServerUpdate(): Result<ServerDeskUpdateStatus> {
            rollbackCalls += 1
            return rollbackResult
        }

        override suspend fun triggerProviderCliUpdate(provider: ProviderId): Result<ProviderCliToolStatus> {
            providerUpdateCalls += 1
            providerUpdateGate?.await()
            return providerUpdateResult
        }
    }

    @Test
    @Config(qualifiers = "w360dp-h1400dp-xhdpi")
    fun aPickedAccountIsReleasedOnlyAfterTheNewTaskIsCreated() {
        val host = hostProfile()
        val snapshot = DeskSnapshot(
            serverVersion = "1", generatedAt = "", estop = EstopState(false),
            bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
            notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
            projects = listOf(RegisteredProject("one", "책방", defaultProvider = "claude")),
        )
        val fake = FakeWorkspace().apply { editResult = Result.failure(IllegalStateException("만들지 못했어요")) }
        val workspace = WorkspaceViewModel(fake, DevicePrefs(RuntimeEnvironment.getApplication()))
        val released = mutableListOf<String?>()
        composeRule.setContent {
            val selection = remember { mutableStateOf<String?>("one") }
            CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                AgentFlowTheme(darkTheme = false) {
                    WorkspaceScreen(
                        onOpenDrawer = {},
                        start = ProjectStart.LIST,
                        host = host, snapshot = snapshot, online = true, scope = host.scope,
                        selected = selection.value, onSelectProject = { selection.value = it },
                        splitProjects = false, workspace = workspace,
                        onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> },
                        onEvidence = {}, onModels = { Result.success(emptyList()) },
                        onBack = {}, onAllWork = {},
                        selectedNewChatAccounts = mapOf(ProviderId("claude") to "acc-1"),
                        holdNewChatAccounts = { { released += it } },
                        accountSlices = listOf(
                            ProviderFailoverSlice(
                                ProviderId("claude"),
                                availableAccounts = persistentListOf(
                                    ProviderAccountItem("acc-1", ProviderId("claude"), "업무용", "oauth", true, 0),
                                ),
                            ),
                        ),
                    )
                }
            }
        }
        composeRule.onNodeWithText("새 작업").performScrollTo().performClick()
        composeRule.onNodeWithText("시작 AI: Claude · 업무용").assertIsDisplayed()
        composeRule.onNode(hasSetTextAction()).performTextInput("정리")
        composeRule.onNodeWithText("대화 열기").performClick()
        composeRule.waitForIdle()
        assertEquals(1, fake.edits)
        assertEquals(emptyList<String?>(), released)
        fake.editResult = Result.success("task-1")
        composeRule.onNodeWithText("대화 열기").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf<String?>("claude"), released)
    }

    @Test
    @Config(qualifiers = "w360dp-h1400dp-xhdpi")
    fun theNewTaskWindowHidesTheStartLineWhenTheDeviceBecomesViewOnly() {
        val host = hostProfile()
        val snapshot = DeskSnapshot(
            serverVersion = "1", generatedAt = "", estop = EstopState(false),
            bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
            notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
            projects = listOf(RegisteredProject("one", "책방", defaultProvider = "claude")),
        )
        val workspace = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        val scope = mutableStateOf(host.scope)
        composeRule.setContent {
            val selection = remember { mutableStateOf<String?>("one") }
            CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                AgentFlowTheme(darkTheme = false) {
                    WorkspaceScreen(
                        onOpenDrawer = {},
                        start = ProjectStart.LIST,
                        host = host, snapshot = snapshot, online = true, scope = scope.value,
                        selected = selection.value, onSelectProject = { selection.value = it },
                        splitProjects = false, workspace = workspace,
                        onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> },
                        onEvidence = {}, onModels = { Result.success(emptyList()) },
                        onBack = {}, onAllWork = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("새 작업").performScrollTo().performClick()
        composeRule.onNodeWithTag("new-chat-start-line", useUnmergedTree = true).assertIsDisplayed()
        composeRule.runOnIdle { scope.value = MobileScope.MOBILE_READONLY.wire }
        composeRule.onNodeWithText("닫기").assertIsDisplayed()
        composeRule.onNodeWithTag("new-chat-start-line", useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun projectDetailCoversTabsAndBackRestoresFilterAndQuery() {
        checkProjectBack(ProjectStart.LIST)
    }

    @Test
    @Config(qualifiers = "sw720dp-w900dp-h800dp-xhdpi")
    fun manageProjectsSplitHeaderClearsSelectionBeforeLeavingSettings() {
        checkProjectBack(ProjectStart.MANAGE)
    }

    private fun checkProjectBack(start: ProjectStart) {
        val host = hostProfile()
        val snapshot = DeskSnapshot(
            serverVersion = "1", generatedAt = "", estop = EstopState(false),
            bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
            notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
            projects = listOf(
                RegisteredProject("one", "책방", pinned = true, sessions = persistentListOf(
                    ProjectSessionSummary("pm", "one", "담당자와 대화", "idle", role = "pm"),
                    ProjectSessionSummary("other", "two", "다른 프로젝트 담당자", "idle", role = "pm"),
                    ProjectSessionSummary("closed", "one", "보관된 대화", "archived", role = "pm"),
                    ProjectSessionSummary("work", "one", "문서 초안", "idle"),
                )),
                RegisteredProject("two", "책방 소식"),
                RegisteredProject("three", "여행", pinned = true),
            ),
        )
        val workspace = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        val opened = mutableListOf<ProjectDrawer>()
        lateinit var back: OnBackPressedDispatcher
        composeRule.setContent {
            back = checkNotNull(LocalOnBackPressedDispatcherOwner.current).onBackPressedDispatcher
            val selection = remember { mutableStateOf<String?>(null) }
            AgentFlowTheme(darkTheme = false) {
                ShellScreen(
                    state = shellUiState(AppDestination.Projects(start), 0, projectDetail = selection.value != null),
                    onAction = { error("탭 이동 없이 목록을 유지해야 합니다") },
                    snackbarHostState = remember { SnackbarHostState() },
                ) { split ->
                    WorkspaceScreen(
                        onOpenDrawer = { opened += it },
                        start = start,
                        host = host, snapshot = snapshot, online = true, scope = host.scope,
                        selected = selection.value, onSelectProject = { selection.value = it },
                        splitProjects = split, workspace = workspace,
                        onRefresh = {}, onSearch = {}, onRequest = {}, onSession = { _, _ -> },
                        onEvidence = {}, onModels = { Result.success(emptyList()) },
                        onBack = { error("프로젝트 목록을 벗어났습니다") }, onAllWork = {},
                    )
                }
            }
        }
        val tab = composeRule.onNode(isSelectable() and hasText("프로젝트"))
        if (start == ProjectStart.LIST) {
            composeRule.onNodeWithText("프로젝트 목록").assertIsDisplayed()
            composeRule.onNodeWithContentDescription("빠른 메뉴 열기").performClick()
            composeRule.onNodeWithContentDescription("최근 대화").performClick()
            assertEquals(listOf(ProjectDrawer.MENU, ProjectDrawer.RECENT), opened)
        }
        composeRule.onNodeWithText("고정").assertDoesNotExist()
        composeRule.onNodeWithText("필터 및 작업").performClick()
        composeRule.onNode(hasSetTextAction()).performTextInput("책방")
        composeRule.onNodeWithText("고정").performClick()
        if (start == ProjectStart.LIST) tab.assertIsDisplayed() else tab.assertDoesNotExist()
        for (systemBack in listOf(true, false)) {
            composeRule.onNodeWithTag("project-one").performClick()
            tab.assertDoesNotExist()
            composeRule.onNodeWithContentDescription("프로젝트 도구").assertIsDisplayed()
            composeRule.onNodeWithText("개요").assertIsSelected()
            composeRule.onNodeWithText("열린 이슈").assertExists()
            composeRule.onNodeWithText("열린 PR").assertExists()
            composeRule.onNodeWithText("Git · 터미널").assertDoesNotExist()
            composeRule.onNodeWithText("담당 봇").performClick().assertIsSelected()
            composeRule.onNodeWithText("담당 봇 목록").assertExists()
            composeRule.onNodeWithText("담당자와 대화").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("문서 초안").assertDoesNotExist()
            composeRule.onNodeWithText("다른 프로젝트 담당자").assertDoesNotExist()
            composeRule.onNodeWithText("보관된 대화").assertDoesNotExist()
            composeRule.onNodeWithText("이슈 · PR").performScrollTo().performClick().assertIsSelected()
            composeRule.onNodeWithText("문서 초안").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("개요").performScrollTo().performClick()
            composeRule.onNodeWithTag("project-manage-toggle").performClick()
            composeRule.onNodeWithText("Git · 터미널").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("project-manage-toggle").performScrollTo().performClick()
            composeRule.onNodeWithText("Git · 터미널").assertDoesNotExist()
            if (start == ProjectStart.MANAGE) composeRule.onNodeWithContentDescription("프로젝트 목록").assertDoesNotExist()
            if (systemBack) composeRule.runOnIdle { back.onBackPressed() }
            else if (start == ProjectStart.LIST) composeRule.onNodeWithContentDescription("프로젝트 목록").performClick()
            else composeRule.onNodeWithContentDescription("뒤로").performClick()
            composeRule.onNodeWithContentDescription("프로젝트 도구").assertDoesNotExist()
            if (start == ProjectStart.LIST) tab.assertIsDisplayed() else tab.assertDoesNotExist()
            composeRule.onNodeWithTag("project-one").assertIsDisplayed()
            composeRule.onNodeWithTag("project-two").assertDoesNotExist()
            composeRule.onNodeWithTag("project-three").assertDoesNotExist()
        }
    }

    @Test
    fun theCompactionRowsStayInGeneralSettingsWhenTheComputerCannotBeReached() {
        val host = hostProfile("mobile:standard")
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))

        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = host,
                    serverVersion = null,
                    reachable = false,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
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
                    updatesState = UpdatesUiState(),
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("일반"))
        composeRule.onNodeWithText("일반").performClick()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("연결 확인 필요"))
        composeRule.onNodeWithTag("compaction-settings").assertExists()
        composeRule.onNodeWithText("연결 확인 필요").assertIsDisplayed()
        composeRule.onNodeWithTag("compaction-auto").assertHasNoClickAction()
    }

    @Test
    fun theReadingScopeIsChosenUnderTheVoiceReadingRow() {
        val chosen = mutableListOf<ReadAloudScope>()
        var prefs by mutableStateOf(DevicePrefsState())
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))

        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = null,
                    serverVersion = null,
                    reachable = false,
                    prefs = prefs,
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = { chosen += it },
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = false,
                    workspace = workspaceVm,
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
                    updatesState = UpdatesUiState(),
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("알림 · 음성"))
        composeRule.onNodeWithText("알림 · 음성").performClick()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("음성 읽기"))
        composeRule.onNodeWithTag("read-aloud-scope").assertDoesNotExist()

        prefs = prefs.copy(readAloud = true)
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("read-aloud-scope").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("전체").performClick()

        assertEquals(listOf(ReadAloudScope.FULL), chosen)
    }

    @Test
    fun theAlertSettingSaysNothingArrivesWhileTheAppIsClosed() {
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = null,
                    serverVersion = null,
                    reachable = true,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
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
                    updatesState = UpdatesUiState(),
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("알림 · 음성"))
        composeRule.onNodeWithText("알림 · 음성").performClick()
        val pushOff = "승인이 필요할 때만 알립니다. 앱이 화면에 떠 있지 않으면 알림이 오지 않습니다"
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(pushOff))
        composeRule.onNodeWithText(pushOff).assertIsDisplayed()
    }

    private class FakeWorkspace : TestWorkspace {
        var edits = 0
        var editResult: Result<String> = Result.success("ok")
        var note: suspend (ProjectQuery.Note) -> Result<ProjectRecord> = { Result.success(ProjectRecord.Note("")) }
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery) = note(query as ProjectQuery.Note)
        override suspend fun catalog(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.CatalogTool>())
        override suspend fun installs(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.InstalledTool>())
        override suspend fun connectors(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.ConnectorHealthSummary>())
        override suspend fun tickets(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.ChannelTicket>())
        override suspend fun flowRuns(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.WorkflowRunSummary>())
        override suspend fun flows(host: HostProfile, bot: String) = Result.success(emptyList<com.agentflow.mobile.domain.repository.BotFlow>())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> {
            edits++
            return editResult
        }
    }

    @Test
    fun projectDraftSurvivesReentryAndSavePublishesOnceEvenAfterLeavingNoteTab() = runTest(testDispatcher) {
        val repository = FakeWorkspace()
        val workspace = WorkspaceViewModel(repository, DevicePrefs(RuntimeEnvironment.getApplication()))
        val host = hostProfile()
        val release = CompletableDeferred<Unit>()
        val writes = mutableListOf<ProjectQuery.Note>()
        repository.note = { change ->
            if (change.text != null) {
                writes += change
                release.await()
            }
            Result.success(ProjectRecord.Note(change.text ?: "initial"))
        }
        val editor = workspace.noteEditor(host, "atlas")
        editor.load()
        advanceUntilIdle()
        editor.edit("draft")
        workspace.forgetNotesOutside(host)
        workspace.noteEditor(host, "atlas").load()
        advanceUntilIdle()
        assertEquals("draft", editor.state.value.text)
        editor.save()
        editor.save()
        advanceUntilIdle()
        assertEquals(listOf(ProjectQuery.Note("draft", "initial")), writes)
        assertEquals("", workspace.noteEditor(host, "other").state.value.text)
        release.complete(Unit)
        advanceUntilIdle()
        val reopened = workspace.noteEditor(host, "atlas")
        assertEquals("draft", reopened.state.value.original)
        reopened.edit("second")
        reopened.save()
        advanceUntilIdle()
        assertEquals(ProjectQuery.Note("second", "draft"), writes.last())
        val replacement = host.copy(pairedAtEpochMs = host.pairedAtEpochMs + 1)
        workspace.forgetNotesOutside(replacement)
        assertEquals("", editor.state.value.text)
        assertEquals("", workspace.noteEditor(replacement, "atlas").state.value.text)
    }

    @Test
    fun noteFailureWithoutMessageCanReloadCommittedValueAndKeepUnsavedText() = runTest(testDispatcher) {
        val repository = FakeWorkspace()
        val workspace = WorkspaceViewModel(repository, DevicePrefs(RuntimeEnvironment.getApplication()))
        val editor = workspace.noteEditor(hostProfile(), "atlas")
        repository.note = { Result.failure(IllegalStateException()) }
        editor.load()
        advanceUntilIdle()
        assertFalse(editor.state.value.failure.isNullOrBlank())
        repository.note = { Result.success(ProjectRecord.Note("old")) }
        editor.load()
        advanceUntilIdle()
        editor.edit("draft")
        repository.note = { Result.failure(IllegalStateException("")) }
        editor.save()
        advanceUntilIdle()
        assertFalse(editor.state.value.failure.isNullOrBlank())
        repository.note = { Result.success(ProjectRecord.Note("new")) }
        editor.load()
        advanceUntilIdle()
        assertEquals("new", editor.state.value.original)
        assertEquals("draft", editor.state.value.text)
    }

    @Test
    fun channelPreviewsStayLocalAndClearAfterDiscardResetAndHostChange() {
        val repository = FakeWorkspace()
        val workspace = WorkspaceViewModel(repository, DevicePrefs(RuntimeEnvironment.getApplication()))
        val host = mutableStateOf(hostProfile())
        composeRule.setContent {
            AgentFlowTheme {
                ConnectionBrowser(host.value, workspace, emptyList(), emptyList(), {}, {}, {}, Modifier)
            }
        }
        fun click(text: String) = composeRule.onNodeWithText(text).performScrollTo().performClick()
        fun enter(label: String, text: String) = composeRule.onNodeWithContentDescription(label).performScrollTo().performTextInput(text)
        click("채널 찾기")
        composeRule.onNodeWithText("연결 탐색").assertIsDisplayed()
        click("전체")
        click("승인 티켓")
        click("발급 미리보기")
        val example = composeRule.onNodeWithText("예시 티켓 · 사용 전 · 실제 코드는 발급하지 않았습니다.")
        example.assertIsDisplayed()
        composeRule.onNodeWithText("표시할 티켓이 없습니다.").assertIsDisplayed()
        click("예시 티켓 폐기")
        example.assertDoesNotExist()
        click("외부 수신")
        val preview = composeRule.onNodeWithText("수신 미리보기")
        preview.assertIsNotEnabled()
        enter("발신자 ID", "operator")
        enter("채널 ID", "chat-1")
        enter("수신 메시지", "/board")
        click("수신 미리보기")
        val result = composeRule.onNodeWithText("Telegram · operator → chat-1\n/board")
        result.performScrollTo().assertIsDisplayed()
        click("입력 지우기")
        result.assertDoesNotExist()
        preview.assertIsNotEnabled()
        enter("발신자 ID", "private-sender")
        composeRule.runOnIdle { host.value = hostProfile(id = "host-2") }
        composeRule.onNodeWithText("private-sender").assertDoesNotExist()
        click("연결 찾기")
        composeRule.onNodeWithText("연결 탐색").assertIsDisplayed()
        assertEquals(0, repository.edits)
    }

    private fun sampleOverview(
        appCap: CapabilityDecision = CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "disabled"),
        cliCap: CapabilityDecision = CapabilityDecision(CapabilityAvailability.AVAILABLE),
        serverUpdate: ServerDeskUpdateStatus? = ServerDeskUpdateStatus(
            currentVersion = "0.7.14",
            latestVersion = "0.7.15",
            updateAvailable = true,
            source = ServerInstallSource.PACKAGED,
            mode = ServerUpdateMode.NOTIFY,
            phase = ServerUpdatePhase.IDLE,
            manualUpdateCommand = "af update",
            installedVersions = persistentListOf(
                ServerInstalledVersion("0.7.14", isCurrent = true, isValid = true),
            ),
        ),
        serverError: String? = null,
        setupError: String? = null,
        capabilitiesError: String? = null,
        hostMode: String? = "normal",
        estopActive: Boolean? = false,
        tools: List<ProviderCliToolStatus> = listOf(
            ProviderCliToolStatus(
                provider = ProviderId("claude"),
                installState = CliInstallState.READY,
                installed = true,
                currentVersion = "1.0.21",
                lastHealthyCache = ProviderCliHealthyCache(version = "1.0.21"),
                latestVersion = "1.0.22",
                newVersionAvailable = true,
                remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                probeHttpStatus = 403,
            ),
            ProviderCliToolStatus(
                provider = ProviderId("codex"),
                installState = CliInstallState.BROKEN,
                installed = false,
                currentVersion = null,
                brokenExecutables = persistentListOf(
                    BrokenCliExecutable("/usr/local/bin/codex", "dangling_link", "broken target", "/missing/codex"),
                ),
                remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                probeHttpStatus = 403,
            ),
            ProviderCliToolStatus(
                provider = ProviderId("agy"),
                installState = CliInstallState.MISSING,
                installed = false,
                currentVersion = null,
                remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                probeHttpStatus = 403,
            ),
        ),
    ) = HostUpdatesOverview(
        serverUpdate = serverUpdate,
        serverHealthyCache = serverUpdate?.toHealthyCacheIfValid(),
        serverUpdateError = serverError,
        setupCheckedAt = "2026-12-13T01:00:00Z",
        setupReady = false,
        providerCliTools = persistentListOf(*tools.toTypedArray()),
        setupError = setupError,
        appSelfUpdateCapability = appCap,
        providersCliUpdateCapability = cliCap,
        capabilitiesError = capabilitiesError,
        hostMode = hostMode,
        estopActive = estopActive,
    )

    @Test
    fun setupFailureWithLatestCliInstalledFalseOverridesPriorReadyCacheAndBlocksExecutionZeroPosts() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewQueue = ArrayDeque(
                listOf(
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            cliCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            tools = listOf(
                                ProviderCliToolStatus(
                                    provider = ProviderId("claude"),
                                    installState = CliInstallState.READY,
                                    installed = true,
                                    currentVersion = "1.0.21",
                                    lastHealthyCache = ProviderCliHealthyCache(version = "1.0.21"),
                                    remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                                ),
                            ),
                        ),
                    ),
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            cliCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            setupError = "setup endpoint 500",
                            tools = listOf(
                                ProviderCliToolStatus(
                                    provider = ProviderId("claude"),
                                    installState = CliInstallState.MISSING,
                                    installed = false,
                                    currentVersion = null,
                                    remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                                ),
                            ),
                        ),
                    ),
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("desktop:owner")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        val firstClaude = vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(CliInstallState.READY, firstClaude.installState)
        assertEquals("1.0.21", firstClaude.currentVersion)
        assertTrue(UpdateAccessPolicy.canRequestProviderCliUpdate("desktop:owner", vm.state.value.overview.providersCliUpdateCapability, firstClaude))

        vm.refreshCheck()
        advanceUntilIdle()

        val afterClaude = vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(CliInstallState.MISSING, afterClaude.installState)
        assertFalse(afterClaude.installed)
        assertFalse(afterClaude.isCurrentlyRunnable)
        assertTrue(afterClaude.isConfirmedUnrunnable)
        assertNull(afterClaude.currentVersion)
        assertEquals("1.0.21", afterClaude.lastHealthyCache?.version)
        assertFalse(UpdateAccessPolicy.canRequestProviderCliUpdate("desktop:owner", vm.state.value.overview.providersCliUpdateCapability, afterClaude))

        vm.requestProviderCliUpdate(ProviderId("claude"))
        advanceUntilIdle()
        assertEquals(0, repo.providerUpdateCalls)
        assertNull(vm.state.value.lastActionMessage)
        assertNotNull(vm.state.value.lastActionError)
    }

    @Test
    fun setupFailureWith403Or409OrUnknownNeverRestoresPriorReadyCacheAndBlocksExecutionZeroPosts() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewQueue = ArrayDeque(
                listOf(
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            cliCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            tools = listOf(
                                ProviderCliToolStatus(
                                    provider = ProviderId("claude"),
                                    installState = CliInstallState.READY,
                                    installed = true,
                                    currentVersion = "1.0.21",
                                    lastHealthyCache = ProviderCliHealthyCache(version = "1.0.21"),
                                    remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                                ),
                                ProviderCliToolStatus(
                                    provider = ProviderId("codex"),
                                    installState = CliInstallState.READY,
                                    installed = true,
                                    currentVersion = "0.42.0",
                                    lastHealthyCache = ProviderCliHealthyCache(version = "0.42.0"),
                                    remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                                ),
                                ProviderCliToolStatus(
                                    provider = ProviderId("agy"),
                                    installState = CliInstallState.READY,
                                    installed = true,
                                    currentVersion = "0.9.0",
                                    lastHealthyCache = ProviderCliHealthyCache(version = "0.9.0"),
                                    remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                                ),
                            ),
                        ),
                    ),
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            cliCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            setupError = "setup unavailable",
                            tools = listOf(
                                ProviderCliToolStatus(
                                    provider = ProviderId("claude"),
                                    installState = CliInstallState.UNKNOWN,
                                    installed = false,
                                    currentVersion = null,
                                    remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                                    probeHttpStatus = 403,
                                ),
                                ProviderCliToolStatus(
                                    provider = ProviderId("codex"),
                                    installState = CliInstallState.UNKNOWN,
                                    installed = false,
                                    currentVersion = null,
                                    remoteUpdateAccess = RemoteUpdateAccess.CONFLICT_409,
                                    probeHttpStatus = 409,
                                    probeError = "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active, HTTP 409).",
                                ),
                                ProviderCliToolStatus(
                                    provider = ProviderId("agy"),
                                    installState = CliInstallState.UNKNOWN,
                                    installed = false,
                                    currentVersion = null,
                                    remoteUpdateAccess = RemoteUpdateAccess.OFFLINE_OR_ERROR,
                                    probeError = "timeout",
                                ),
                            ),
                        ),
                    ),
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("desktop:owner")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        vm.refreshCheck()
        advanceUntilIdle()

        val claude = vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("claude") }
        val codex = vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("codex") }
        val agy = vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("agy") }

        assertEquals(CliInstallState.UNKNOWN, claude.installState)
        assertTrue(claude.isUnknownState)
        assertFalse(claude.isConfirmedUnrunnable)
        assertNull(claude.currentVersion)
        assertEquals("1.0.21", claude.lastHealthyCache?.version)
        assertEquals(RemoteUpdateAccess.SERVER_FORBIDDEN_403, claude.remoteUpdateAccess)

        assertEquals(CliInstallState.UNKNOWN, codex.installState)
        assertNull(codex.currentVersion)
        assertEquals("0.42.0", codex.lastHealthyCache?.version)
        assertEquals(RemoteUpdateAccess.CONFLICT_409, codex.remoteUpdateAccess)
        assertEquals(409, codex.probeHttpStatus)

        assertEquals(CliInstallState.UNKNOWN, agy.installState)
        assertNull(agy.currentVersion)
        assertEquals("0.9.0", agy.lastHealthyCache?.version)
        assertEquals(RemoteUpdateAccess.OFFLINE_OR_ERROR, agy.remoteUpdateAccess)

        vm.requestProviderCliUpdate(ProviderId("claude"))
        vm.requestProviderCliUpdate(ProviderId("codex"))
        vm.requestProviderCliUpdate(ProviderId("agy"))
        advanceUntilIdle()
        assertEquals(0, repo.providerUpdateCalls)
    }

    @Test
    fun previouslyAvailableThenCapabilityUnavailableThenSnapshotFailureBlocksRetryPostZeroCalls() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewQueue = ArrayDeque(
                listOf(
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            cliCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                        ),
                    ),
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                            cliCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                            capabilitiesError = "snapshot 503",
                        ),
                    ),
                ),
            )
            installResult = Result.failure(
                UpdateActionException(
                    kind = UpdateActionFailureKind.CAPABILITY_UNAVAILABLE,
                    code = "capability_unavailable",
                    httpStatus = 503,
                    capability = "app.self_update",
                    reason = "disabled",
                    message = "disabled",
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("mobile:standard")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        assertEquals(CapabilityAvailability.AVAILABLE, vm.state.value.overview.appSelfUpdateCapability.availability)

        vm.requestServerInstall()
        advanceUntilIdle()
        assertEquals(1, repo.installCalls)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, vm.state.value.overview.serverRuntimeBlockReason)
        assertEquals(CapabilityAvailability.UNAVAILABLE, vm.state.value.overview.appSelfUpdateCapability.availability)

        vm.refreshCheck()
        advanceUntilIdle()

        assertEquals(CapabilityAvailability.UNKNOWN, vm.state.value.overview.appSelfUpdateCapability.availability)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, vm.state.value.overview.serverRuntimeBlockReason)
        assertFalse(UpdateAccessPolicy.canRequestServerInstall("mobile:standard", vm.state.value.overview))

        vm.requestServerInstall()
        vm.requestServerRestart()
        vm.requestServerRollback()
        advanceUntilIdle()

        assertEquals(1, repo.installCalls)
        assertEquals(0, repo.restartCalls)
        assertEquals(0, repo.rollbackCalls)
    }

    @Test
    fun serverFailureWithBlankCurrentVersionSeparatesObservedFromPreservedConfirmation() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewResult = Result.success(
                sampleOverview(
                    appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                ),
            )
            installResult = Result.success(
                ServerDeskUpdateStatus(
                    currentVersion = "",
                    latestVersion = "0.7.15",
                    phase = ServerUpdatePhase.FAILED,
                    installError = "checksum verification failed",
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("mobile:standard")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        vm.requestServerInstall()
        advanceUntilIdle()

        val status = vm.state.value.overview.serverUpdate
        assertNotNull(status)
        assertEquals("", status?.currentVersion)
        assertEquals("0.7.14", vm.state.value.overview.serverHealthyCache?.version)
        assertNull(status?.preservedVersionAfterFailure)
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("기존 버전 유지 미확인"))
    }

    @Test
    fun mobilePolicyVsUnknownCapabilityPrecedenceIsConsistentAcrossPolicyViewModelAndSummary() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewResult = Result.success(
                sampleOverview(
                    appCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                    cliCap = CapabilityDecision(CapabilityAvailability.UNKNOWN),
                    capabilitiesError = "snapshot offline",
                    tools = listOf(
                        ProviderCliToolStatus(
                            provider = ProviderId("claude"),
                            installState = CliInstallState.READY,
                            installed = true,
                            currentVersion = "1.0.21",
                            remoteUpdateAccess = RemoteUpdateAccess.AVAILABLE,
                        ),
                    ),
                ),
            )
        }
        val mobileVm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("mobile:standard")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )
        mobileVm.load(refresh = false)
        advanceUntilIdle()

        val mobileClaude = mobileVm.state.value.overview.providerCliTools.first()
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, mobileClaude.remoteUpdateAccess)
        assertTrue(
            UpdateAccessPolicy.remoteInstallBoundarySummary("mobile:standard", mobileVm.state.value.overview)
                .contains("CLI 모바일 정책 차단"),
        )
        mobileVm.requestProviderCliUpdate(ProviderId("claude"))
        advanceUntilIdle()
        assertEquals(0, repo.providerUpdateCalls)
        assertEquals(UpdateRemoteBlockReason.MOBILE_POLICY_BLOCKED, mobileVm.state.value.lastBlockedReason)

        val desktopVm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("desktop:owner")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )
        desktopVm.load(refresh = false)
        advanceUntilIdle()

        val desktopClaude = desktopVm.state.value.overview.providerCliTools.first()
        assertEquals(RemoteUpdateAccess.CAPABILITY_UNKNOWN, desktopClaude.remoteUpdateAccess)
        assertTrue(
            UpdateAccessPolicy.remoteInstallBoundarySummary("desktop:owner", desktopVm.state.value.overview)
                .contains("CLI 기능 표지 미확인"),
        )
        desktopVm.requestProviderCliUpdate(ProviderId("claude"))
        advanceUntilIdle()
        assertEquals(0, repo.providerUpdateCalls)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_UNKNOWN, desktopVm.state.value.lastBlockedReason)
    }

    @Test
    fun offlineRefreshMovesLiveStateToUnknownWhilePreservingDisplayOnlyHealthyCacheAndClearsOnHostChange() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewQueue = ArrayDeque(
                listOf(
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            cliCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                        ),
                    ),
                    Result.failure(
                        UpdateActionException(
                            kind = UpdateActionFailureKind.OFFLINE,
                            code = "network_error",
                            message = "호스트에 연결하지 못했습니다.",
                        ),
                    ),
                ),
            )
        }
        val hostRepo = FakeHostRepo(hostProfile("mobile:standard", id = "host-1"))
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        assertNotNull(vm.state.value.overview.serverUpdate)
        assertEquals("0.7.14", vm.state.value.overview.serverHealthyCache?.version)
        assertEquals(CliInstallState.READY, vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("claude") }.installState)

        vm.refreshCheck()
        advanceUntilIdle()

        assertNull(vm.state.value.overview.serverUpdate)
        assertEquals("0.7.14", vm.state.value.overview.serverHealthyCache?.version)
        assertFalse(UpdateAccessPolicy.canRequestServerInstall("mobile:standard", vm.state.value.overview))
        val offlineClaude = vm.state.value.overview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(CliInstallState.UNKNOWN, offlineClaude.installState)
        assertFalse(offlineClaude.isCurrentlyRunnable)
        assertNull(offlineClaude.currentVersion)
        assertEquals("1.0.21", offlineClaude.lastHealthyCache?.version)
        assertNull(vm.state.value.lastActionMessage)
        assertTrue(vm.state.value.lastActionError.orEmpty().contains("호스트에 연결하지 못했습니다"))

        val secondHost = hostProfile("mobile:standard", id = "host-2")
        hostRepo.activeProfile.value = secondHost
        vm.syncConnectionAndLoad(null)
        assertNull(vm.state.value.overview.serverHealthyCache)
        assertTrue(vm.state.value.overview.providerCliTools.isEmpty())
    }

    @Test
    fun initialSetupFailureWithoutPriorGoodObservationOmitsCachedLabelAndPreservesReadOnlyWithCliError() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewResult = Result.success(
                HostUpdatesOverview(
                    serverUpdate = null,
                    serverHealthyCache = null,
                    serverUpdateError = "updates 503",
                    setupError = "setup 503",
                    providerCliTools = persistentListOf(
                        ProviderCliToolStatus(
                            provider = ProviderId("claude"),
                            installState = CliInstallState.UNKNOWN,
                            installed = false,
                            remoteUpdateAccess = RemoteUpdateAccess.READ_ONLY_BLOCKED,
                            probeError = "CLI probe failed",
                        ),
                    ),
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("mobile:readonly")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()

        assertNull(vm.state.value.overview.serverHealthyCache)
        assertFalse(vm.state.value.overview.hasProviderHealthyCache)
        val cliSummary = UpdateAccessPolicy.cliDiagnosticsSummary(
            tools = vm.state.value.overview.providerCliTools,
            setupError = vm.state.value.overview.setupError,
        )
        assertFalse(cliSummary.contains("캐시"))
        assertFalse(cliSummary.contains("이전 정상 관측"))
        assertTrue(cliSummary.contains("진단 실패"))

        val serverSummary = UpdateAccessPolicy.serverDiagnosticsSummary(
            fallbackServerVersion = null,
            status = vm.state.value.overview.serverUpdate,
            healthyCache = vm.state.value.overview.serverHealthyCache,
            error = vm.state.value.overview.serverUpdateError,
        )
        assertFalse(serverSummary.contains("캐시"))
        assertEquals("확인 실패", serverSummary)

        val boundary = UpdateAccessPolicy.remoteInstallBoundarySummary("mobile:readonly", vm.state.value.overview)
        assertTrue(boundary.contains("보기만 권한"))
        assertTrue(boundary.contains("CLI 조회 오류"))
    }

    @Test
    fun transientBlockClearsOnServerConfirmationWhilePermanentStaysAndRevoked401HasZeroMutations() = runTest {
        val repo = FakeUpdatesRepo().apply {
            overviewQueue = ArrayDeque(
                listOf(
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            hostMode = "boot-hold",
                            estopActive = true,
                        ),
                    ),
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            hostMode = "normal",
                            estopActive = false,
                        ),
                    ),
                    Result.failure(UnauthorizedSessionException()),
                ),
            )
        }
        val host = hostProfile("mobile:standard")
        val sessionExpiry = SessionExpiry()
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(host),
            sessionExpiry = sessionExpiry,
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()
        assertEquals(UpdateRemoteBlockReason.HOST_BOOT_HOLD, vm.state.value.overview.serverRuntimeBlockReason)

        vm.refreshCheck()
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverRuntimeBlockReason)
        assertTrue(UpdateAccessPolicy.canRequestServerInstall("mobile:standard", vm.state.value.overview))

        vm.refreshCheck()
        advanceUntilIdle()
        assertTrue(vm.state.value.authExpired)
        assertTrue(sessionExpiry.isExpired(host))
        vm.requestServerInstall()
        vm.requestProviderCliUpdate(ProviderId("claude"))
        advanceUntilIdle()
        assertEquals(0, repo.installCalls)
        assertEquals(0, repo.providerUpdateCalls)
    }

    @Test
    fun bootHold409LatchPersistsAcrossBootHoldRefreshAndClearsOnNormalAndReentryGuardBlocksDuplicateMutations() = runTest {
        val installGate = CompletableDeferred<Unit>()
        val repo = FakeUpdatesRepo().apply {
            this.installGate = installGate
            overviewQueue = ArrayDeque(
                listOf(
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            hostMode = "normal",
                            estopActive = false,
                        ),
                    ),
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            hostMode = "boot-hold",
                            estopActive = false,
                        ),
                    ),
                    Result.success(
                        sampleOverview(
                            appCap = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                            hostMode = "normal",
                            estopActive = false,
                        ),
                    ),
                ),
            )
            installResult = Result.failure(
                UpdateActionException(
                    kind = UpdateActionFailureKind.HOST_BOOT_HOLD,
                    code = "host_boot_hold",
                    httpStatus = 409,
                    message = "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다 (HTTP 409).",
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = FakeHostRepo(hostProfile("mobile:standard")),
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )

        vm.load(refresh = false)
        advanceUntilIdle()

        vm.requestServerInstall()
        vm.requestServerInstall()
        vm.requestServerRestart()
        vm.requestServerRollback()
        vm.requestProviderCliUpdate(ProviderId("claude"))
        assertTrue(vm.state.value.isMutating)
        installGate.complete(Unit)
        advanceUntilIdle()

        assertEquals(1, repo.installCalls)
        assertEquals(0, repo.restartCalls)
        assertEquals(0, repo.rollbackCalls)
        assertEquals(0, repo.providerUpdateCalls)
        assertEquals(UpdateRemoteBlockReason.HOST_BOOT_HOLD, vm.state.value.overview.serverRuntimeBlockReason)

        vm.refreshCheck()
        advanceUntilIdle()
        assertEquals(UpdateRemoteBlockReason.HOST_BOOT_HOLD, vm.state.value.overview.serverRuntimeBlockReason)
        assertFalse(UpdateAccessPolicy.canRequestServerInstall("mobile:standard", vm.state.value.overview))

        vm.refreshCheck()
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverRuntimeBlockReason)
        assertTrue(UpdateAccessPolicy.canRequestServerInstall("mobile:standard", vm.state.value.overview))
    }

    @Test
    fun nonSemVerNeverClaimsUpToDateOrAvailableAndPartial403IsReportedAndRepairClearsCachesOutsideSettings() = runTest {
        val devStatus = ServerDeskUpdateStatus(
            currentVersion = "dev",
            latestVersion = "0.7.15",
            updateAvailable = true,
            checkEnabled = true,
        )
        assertFalse(devStatus.effectiveUpdateAvailable)
        assertFalse(devStatus.isConfirmedUpToDate)
        val devDiag = UpdateAccessPolicy.serverDiagnosticsSummary(null, devStatus, null, null)
        assertFalse(devDiag.contains("최신"))
        assertTrue(devDiag.contains("확인 불가"))

        val unknownLatestStatus = ServerDeskUpdateStatus(
            currentVersion = "0.7.14",
            latestVersion = "unknown",
            updateAvailable = false,
            checkEnabled = true,
        )
        assertFalse(unknownLatestStatus.effectiveUpdateAvailable)
        assertFalse(unknownLatestStatus.isConfirmedUpToDate)
        val unknownDiag = UpdateAccessPolicy.serverDiagnosticsSummary(null, unknownLatestStatus, null, null)
        assertFalse(unknownDiag.contains("최신"))
        assertTrue(unknownDiag.contains("확인 불가"))

        val partial403Overview = sampleOverview(
            tools = listOf(
                ProviderCliToolStatus(
                    provider = ProviderId("claude"),
                    installState = CliInstallState.READY,
                    installed = true,
                    currentVersion = "1.0.21",
                    remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                    probeHttpStatus = 403,
                ),
                ProviderCliToolStatus(
                    provider = ProviderId("codex"),
                    installState = CliInstallState.READY,
                    installed = true,
                    currentVersion = "0.42.0",
                    remoteUpdateAccess = RemoteUpdateAccess.MOBILE_POLICY_BLOCKED,
                ),
            ),
        )
        val boundarySummary = UpdateAccessPolicy.remoteInstallBoundarySummary("mobile:standard", partial403Overview)
        assertTrue(boundarySummary.contains("CLI 일부 서버 거절 (HTTP 403)"))

        val initialHost = hostProfile(scope = "mobile:standard", id = "host-1", pairedAtEpochMs = 100L)
        val hostRepo = FakeHostRepo(initialHost)
        val repo = FakeUpdatesRepo().apply {
            overviewResult = Result.success(
                sampleOverview(
                    appCap = CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "disabled"),
                ),
            )
        }
        val vm = UpdatesViewModel(
            updatesRepository = repo,
            hostRepository = hostRepo,
            sessionExpiry = SessionExpiry(),
            androidAppInfo = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
        )
        vm.load(refresh = false)
        advanceUntilIdle()
        assertEquals("0.7.14", vm.state.value.overview.serverHealthyCache?.version)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, vm.state.value.overview.serverRuntimeBlockReason)
        assertTrue(vm.state.value.overview.providerCliTools.isNotEmpty())

        hostRepo.activeProfile.value = hostProfile(scope = "mobile:standard", id = "host-1", pairedAtEpochMs = 200L)
        advanceUntilIdle()
        assertNull(vm.state.value.overview.serverHealthyCache)
        assertNull(vm.state.value.overview.serverRuntimeBlockReason)
        assertTrue(vm.state.value.overview.providerCliTools.isEmpty())
    }

    @Test
    fun settingsDevicesAndDiagnosticsRenderSeparatedAppServerCliAndUnknownVsUnrunnableAnd409Vs403() {
        val host = hostProfile("mobile:standard")
        val updatesState = UpdatesUiState(
            androidApp = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
            activeScope = "mobile:standard",
            overview = HostUpdatesOverview(
                serverUpdate = ServerDeskUpdateStatus(
                    currentVersion = "",
                    latestVersion = "0.7.15",
                    updateAvailable = false,
                    phase = ServerUpdatePhase.FAILED,
                    installError = "checksum mismatch",
                    remoteInstallBlockedReason = UpdateRemoteBlockReason.CAPABILITY_DISABLED,
                ),
                serverHealthyCache = ServerHealthyCache(version = "0.7.14", latestVersion = "0.7.15"),
                serverRuntimeBlockReason = UpdateRemoteBlockReason.CAPABILITY_DISABLED,
                setupError = "setup 503",
                appSelfUpdateCapability = CapabilityDecision(CapabilityAvailability.UNAVAILABLE, "disabled"),
                providersCliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                providerCliTools = persistentListOf(
                    ProviderCliToolStatus(
                        provider = ProviderId("claude"),
                        installState = CliInstallState.UNKNOWN,
                        installed = false,
                        currentVersion = null,
                        lastHealthyCache = ProviderCliHealthyCache(version = "1.0.21"),
                        remoteUpdateAccess = RemoteUpdateAccess.CONFLICT_409,
                        probeHttpStatus = 409,
                        probeError = "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active, HTTP 409).",
                        lastUpdate = ProviderCliLastUpdate(
                            startedAt = "2026-12-13T01:00:00Z",
                            finishedAt = "2026-12-13T01:00:10Z",
                            outcome = CliUpdateOutcome.FAILED,
                            beforeVersion = "1.0.21",
                            detail = "timeout",
                        ),
                    ),
                    ProviderCliToolStatus(
                        provider = ProviderId("codex"),
                        installState = CliInstallState.MISSING,
                        installed = false,
                        currentVersion = null,
                        lastHealthyCache = ProviderCliHealthyCache(version = "0.42.0"),
                        remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                        probeHttpStatus = 403,
                    ),
                    ProviderCliToolStatus(
                        provider = ProviderId("agy"),
                        installState = CliInstallState.BROKEN,
                        installed = false,
                        currentVersion = null,
                        brokenExecutables = persistentListOf(
                            BrokenCliExecutable("/usr/local/bin/agy", "dangling_link", "broken target"),
                        ),
                        remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                        probeHttpStatus = 403,
                    ),
                ),
            ),
            lastActionError = "setup 503",
        )
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))

        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = host,
                    serverVersion = "0.7.14",
                    reachable = true,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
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
                    updatesState = updatesState,
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()

        val list = composeRule.onNode(hasScrollToNodeAction())
        list.performScrollToNode(hasTestTag("update-android-app-card"))
        composeRule.onNodeWithTag("update-android-app-card").assertIsDisplayed()
        composeRule.onNodeWithText("0.7.12").assertIsDisplayed()

        list.performScrollToNode(hasTestTag("update-server-card"))
        composeRule.onNodeWithTag("update-server-failed-unpreserved").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("0.7.14 (유지 미확인)").performScrollTo().assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithText("기존 버전 유지: 0.7.14").fetchSemanticsNodes().size)

        list.performScrollToNode(hasTestTag("update-cli-card-claude"))
        composeRule.onNodeWithText("1.0.21 (현재 확인 불가)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("충돌·보류 · HTTP 409").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("업데이트 실패 · 현재 상태 확인 불가").performScrollTo().assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithText("1.0.21 (현재 실행 불가)").fetchSemanticsNodes().size)

        list.performScrollToNode(hasTestTag("update-cli-card-codex"))
        composeRule.onNodeWithText("0.42.0 (현재 미설치)").performScrollTo().assertIsDisplayed()
        composeRule.onNode(
            hasText("서버 거절 · HTTP 403") and hasAnyAncestor(hasTestTag("update-cli-card-codex")),
        ).performScrollTo().assertIsDisplayed()

        list.performScrollToNode(hasText("문제 해결 정보"))
        composeRule.onNodeWithText("문제 해결 정보").performClick()
        composeRule.onNodeWithText("Android 앱 (스토어)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("원격 설치 경계").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun nonSemVerServerCardNeverDisplaysUpToDatePill() {
        val host = hostProfile("mobile:standard")
        val updatesState = UpdatesUiState(
            androidApp = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
            activeScope = "mobile:standard",
            overview = HostUpdatesOverview(
                serverUpdate = ServerDeskUpdateStatus(
                    currentVersion = "dev",
                    latestVersion = "0.7.15",
                    updateAvailable = false,
                    checkEnabled = true,
                    phase = ServerUpdatePhase.IDLE,
                ),
            ),
        )
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))

        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = host,
                    serverVersion = "dev",
                    reachable = true,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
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
                    updatesState = updatesState,
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("update-server-card"))
        composeRule.onNodeWithTag("update-server-card").assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithText("최신 버전").fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("새 버전 있음").fetchSemanticsNodes().size)
        composeRule.onNode(
            hasText("확인 불가") and hasAnyAncestor(hasTestTag("update-server-card")),
        ).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun installedLoggedOutProviderAndGithubCliShowLoginRequiredWithVersionPreserved() {
        val host = hostProfile("mobile:standard")
        val updatesState = UpdatesUiState(
            androidApp = AndroidAppUpdateInfo(installedVersion = "0.7.12", versionCode = 712),
            activeScope = "mobile:standard",
            overview = HostUpdatesOverview(
                serverUpdate = ServerDeskUpdateStatus(
                    currentVersion = "0.7.14",
                    checkEnabled = false,
                    phase = ServerUpdatePhase.IDLE,
                ),
                providerCliTools = persistentListOf(
                    ProviderCliToolStatus(
                        provider = ProviderId("claude"),
                        label = "Claude Code",
                        installState = CliInstallState.WARNING,
                        installed = true,
                        currentVersion = "2.1.101",
                        executablePath = "/usr/local/bin/claude",
                        loggedIn = false,
                        setupMessage = "Claude Code 로그인이 필요합니다",
                        remoteUpdateAccess = RemoteUpdateAccess.SERVER_FORBIDDEN_403,
                        remoteBlockMessage = "서버가 모바일 세션의 원격 CLI 업데이트를 거절했습니다 (HTTP 403).",
                    ),
                ),
                systemCliTools = persistentListOf(
                    SystemCliToolStatus(
                        id = "github",
                        label = "GitHub CLI",
                        installState = CliInstallState.WARNING,
                        installed = true,
                        version = "2.67.0",
                        executablePath = "/opt/homebrew/bin/gh",
                        loggedIn = false,
                        message = "GitHub CLI 로그인이 필요합니다",
                    ),
                ),
            ),
        )
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))

        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = host,
                    serverVersion = "0.7.14",
                    reachable = true,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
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
                    updatesState = updatesState,
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        val list = composeRule.onNode(hasScrollToNodeAction())
        list.performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()
        list.performScrollToNode(hasTestTag("update-cli-card-claude"))
        composeRule.onNode(
            hasText("로그인 필요") and hasAnyAncestor(hasTestTag("update-cli-card-claude")),
        ).performScrollTo().assertIsDisplayed()
        composeRule.onNode(
            hasText("2.1.101") and hasAnyAncestor(hasTestTag("update-cli-card-claude")),
        ).performScrollTo().assertIsDisplayed()
        composeRule.onNode(
            hasText("Claude Code 로그인이 필요합니다") and hasAnyAncestor(hasTestTag("update-cli-card-claude")),
        ).performScrollTo().assertIsDisplayed()
        assertEquals(
            0,
            composeRule.onAllNodes(
                hasText("미설치") and hasAnyAncestor(hasTestTag("update-cli-card-claude")),
            ).fetchSemanticsNodes().size,
        )
        assertEquals(
            0,
            composeRule.onAllNodes(
                hasText("설치되지 않았거나 깨진 CLI는 원격으로 설치하지 않습니다. 데스크톱에서 직접 설치하세요.") and
                    hasAnyAncestor(hasTestTag("update-cli-card-claude")),
            ).fetchSemanticsNodes().size,
        )

        list.performScrollToNode(hasTestTag("update-system-cli-card"))
        composeRule.onNode(
            hasText("로그인 필요") and hasAnyAncestor(hasTestTag("update-system-cli-card")),
        ).performScrollTo().assertIsDisplayed()
        composeRule.onNode(
            hasText("2.67.0 · GitHub CLI 로그인이 필요합니다") and hasAnyAncestor(hasTestTag("update-system-cli-card")),
        ).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun devicesLinkRoutesToModelsCliUpdatesTabAndDisplaysReadOnlyStatusWithoutMutations() {
        val updatesState = UpdatesUiState(
            activeScope = "mobile:standard",
            overview = HostUpdatesOverview(
                providersCliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
                providerCliTools = persistentListOf(
                    ProviderCliToolStatus(
                        provider = ProviderId("codex"),
                        label = "Codex CLI",
                        installState = CliInstallState.READY,
                        installed = true,
                        currentVersion = "0.179.0",
                        latestVersion = "0.180.0",
                        newVersionAvailable = true,
                        checkStatus = CliUpdateCheckStatus.UPDATE_AVAILABLE,
                        checkedAt = "2026-12-20T01:00:00Z",
                        installMethod = "native",
                        autoUpdate = ProviderCliAutoUpdateReadOnly(
                            enabled = true,
                            effectiveEnabled = true,
                            deferReason = "release_soak_pending",
                            nextEligibleAt = "2026-12-20T00:00:00Z",
                        ),
                        postUpdateCheck = ProviderCliPostUpdateCheckSummary(
                            status = CliPostUpdateCheckStatus.DEGRADED,
                            issues = persistentListOf("mcp: reconnect required"),
                        ),
                        remoteUpdateAccess = RemoteUpdateAccess.MOBILE_POLICY_BLOCKED,
                    ),
                ),
            ),
        )

        val host = hostProfile("mobile:standard")
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))

        composeRule.setContent {
            AgentFlowTheme {
                SettingsScreen(
                    host = host,
                    serverVersion = "0.7.15",
                    reachable = true,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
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
                    updatesState = updatesState,
                    onRefreshUpdates = {},
                    onRequestProviderCliUpdate = {},
                )
            }
        }

        val list = composeRule.onNode(hasScrollToNodeAction())
        list.performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()

        list.performScrollToNode(hasTestTag("settings-devices-open-cli-updates"))
        composeRule.onNodeWithTag("settings-devices-open-cli-updates").performClick()

        list.performScrollToNode(hasTestTag("settings-models-tab-cli-updates"))
        composeRule.onNodeWithTag("settings-models-tab-cli-updates").assertIsDisplayed()
        list.performScrollToNode(hasTestTag("provider-cli-readonly-banner"))
        composeRule.onNodeWithTag("provider-cli-readonly-banner").assertIsDisplayed()
        list.performScrollToNode(hasTestTag("update-cli-card-codex"))
        composeRule.onNode(
            hasText("새 버전 있음 (0.180.0)") and hasAnyAncestor(hasTestTag("update-cli-card-codex")),
        ).performScrollTo().assertIsDisplayed()
        composeRule.onNode(
            hasText("자동 업데이트 (읽기 전용)") and hasAnyAncestor(hasTestTag("update-cli-card-codex")),
        ).performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("update-cli-post-check-codex").performScrollTo().assertIsDisplayed()
        assertEquals(
            0,
            composeRule.onAllNodes(hasTestTag("update-cli-trigger-codex")).fetchSemanticsNodes().size,
        )
    }

    private fun registeredHost(id: String, name: String, active: Boolean, scope: String) = HostProfile(
        id = id,
        displayName = name,
        baseUrl = "https://$id.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = scope,
        isActive = active,
    )

    @Test
    fun registeredComputersCanBeSwitchedAndRemovedFromSettings() {
        val longName = "회의실 옆에 있는 이름이 아주 긴 두 번째 작업 컴퓨터 ".repeat(3).trim()
        val repo = InMemoryHostRepository(
            listOf(
                registeredHost("desk-a", "첫 컴퓨터", active = true, scope = MobileScope.MOBILE_READONLY.wire),
                registeredHost("desk-b", longName, active = false, scope = MobileScope.MOBILE_STANDARD.wire),
            ),
        )
        val vm = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo))
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        var dark by mutableStateOf(true)
        composeRule.setContent {
            val connection by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = dark) {
                SettingsScreen(
                    host = connection.activeProfile,
                    serverVersion = null,
                    reachable = false,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = false,
                    workspace = workspaceVm,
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
                    updatesState = UpdatesUiState(),
                    hosts = connection.profiles,
                    hostsBusy = connection.isBusy,
                    onSwitchHost = vm::switchHost,
                    onRemoveHost = vm::removeHost,
                )
            }
        }
        fun settle() {
            testDispatcher.scheduler.runCurrent()
            composeRule.waitForIdle()
        }
        settle()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()
        fun scrollTo(tag: String) = composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag(tag))
        listOf(true, false).forEach { isDark ->
            dark = isDark
            settle()
            scrollTo("settings-registered-hosts")
            composeRule.onNodeWithText(longName).performScrollTo().assertIsDisplayed()
        }
        assertEquals(0, composeRule.onAllNodesWithTag("settings-host-switch-desk-a").fetchSemanticsNodes().size)

        val gate = CompletableDeferred<Unit>()
        repo.gate = gate
        composeRule.onNodeWithTag("settings-host-switch-desk-b").performScrollTo().performClick()
        settle()
        composeRule.onNodeWithTag("settings-host-switch-desk-b").assertIsNotEnabled()
        composeRule.onNodeWithTag("settings-host-remove-desk-a").assertIsNotEnabled()
        composeRule.runOnIdle {
            vm.switchHost("desk-b")
            vm.removeHost("desk-a")
        }
        gate.complete(Unit)
        settle()
        assertEquals(listOf("desk-b"), repo.switched)
        assertEquals(emptyList<String>(), repo.removed)
        assertEquals("desk-b", vm.state.value.activeProfile?.id)

        scrollTo("settings-registered-hosts")
        composeRule.onNodeWithTag("settings-host-remove-desk-a").performScrollTo().performClick()
        composeRule.onNodeWithText("취소").performClick()
        assertEquals(emptyList<String>(), repo.removed)
        composeRule.onNodeWithTag("settings-host-remove-desk-a").performScrollTo().performClick()
        composeRule.onNodeWithText("지우기").performClick()
        settle()
        assertEquals(listOf("desk-a"), repo.removed)
        assertEquals(listOf("desk-b"), vm.state.value.profiles.map { it.id })

        composeRule.runOnIdle { vm.switchHost("desk-a") }
        settle()
        assertEquals("선택한 호스트를 찾을 수 없습니다", vm.state.value.errorMessage)
        assertEquals("desk-b", vm.state.value.activeProfile?.id)
    }

    @Test
    fun theOpenRemovalConfirmationSurvivesAThemeChangeWhileDevicesReload() {
        val hosts = listOf(
            registeredHost("desk-a", "첫 컴퓨터", active = true, scope = MobileScope.MOBILE_STANDARD.wire),
            registeredHost("desk-b", "둘째 컴퓨터", active = false, scope = MobileScope.MOBILE_STANDARD.wire),
        )
        val removed = mutableListOf<String>()
        val loaded = Loadable.Loaded(
            DeviceOverview(
                devices = listOf(PairedDevice("d1", "이 휴대폰", MobileScope.MOBILE_STANDARD.wire, 1L, isCurrent = true)),
                apnsEnabled = false,
                fcmEnabled = false,
            ),
        )
        var devices by mutableStateOf<Loadable<DeviceOverview>>(loaded)
        val workspaceVm = WorkspaceViewModel(FakeWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        val restoration = StateRestorationTester(composeRule)
        restoration.setContent {
            AgentFlowTheme(darkTheme = true) {
                SettingsScreen(
                    host = hosts.first(),
                    serverVersion = null,
                    reachable = false,
                    prefs = DevicePrefsState(),
                    onNotifications = {},
                    onReadAloud = {},
                    onReadAloudScope = {},
                    onQuietHours = {},
                    onQuietRange = { _, _ -> },
                    onDisplayMode = {},
                    onFollowUps = {},
                    onProjects = {},
                    onSchedules = {},
                    onBots = {},
                    writable = true,
                    workspace = workspaceVm,
                    onOpenScope = {},
                    onOpenUsage = {},
                    onOpenIncidents = {},
                    onOpenReference = {},
                    onOpenPairing = {},
                    onSignOut = {},
                    devices = devices,
                    nowMs = 1_700_000_000_000L,
                    onLoadDevices = { devices = Loadable.Loading },
                    onRevokeCurrentDevice = {},
                    onRegisterBiometric = {},
                    onBack = {},
                    updatesState = UpdatesUiState(),
                    hosts = hosts,
                    hostsBusy = false,
                    onSwitchHost = {},
                    onRemoveHost = { removed += it },
                )
            }
        }
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("기기 · 업데이트"))
        composeRule.onNodeWithText("기기 · 업데이트").performClick()
        composeRule.runOnIdle { devices = loaded }
        composeRule.waitForIdle()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("settings-registered-hosts"))
        composeRule.onNodeWithTag("settings-host-remove-desk-b").performScrollTo().performClick()
        composeRule.onNodeWithText("지우기").assertIsDisplayed()

        restoration.emulateSavedInstanceStateRestore()
        composeRule.runOnIdle { devices = Loadable.Loading }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("지우기").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals(listOf("desk-b"), removed)
    }
}
