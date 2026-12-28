package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.FavoriteModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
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
import com.agentflow.mobile.ui.FavoriteModelsController
import com.agentflow.mobile.ui.rememberFavoriteModels
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.ChatModelPickerSheet
import com.agentflow.mobile.ui.components.ChatRunPermission
import com.agentflow.mobile.ui.components.FavoriteErrorEvent
import com.agentflow.mobile.ui.components.FavoriteModelsSource
import com.agentflow.mobile.ui.components.LocalFavoriteModels
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.formatPermissionOptionLabelKo
import com.agentflow.mobile.ui.components.providerRailGlyph
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.ProjectEditor
import com.agentflow.mobile.ui.screens.ProjectForm
import com.agentflow.mobile.ui.screens.resolveHomeComposerPermissionMode
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class NaraParityR2Test {
    @get:Rule
    val compose = createComposeRule()

    private val testHost = HostProfile(
        id = "host-1",
        displayName = "Studio Mac",
        baseUrl = "http://127.0.0.1:19129",
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = MobileScope.MOBILE_STANDARD.wire,
    )

    @Test
    fun lightModeSurfaceTokensMatchNaraSpec() {
        assertEquals(Color(0xFFF3F3F5), AgentFlowLightColors.lift)
        assertEquals(Color(0xFFFFFFFF), AgentFlowLightColors.liftControl)
    }

    @Test
    fun modelPickerOptionLabelsFollowNaraCopy() {
        assertEquals("먼저 묻기", formatPermissionOptionLabelKo("승인 후 수정"))
        assertEquals("자동", formatPermissionOptionLabelKo("자동 수정"))
        assertEquals("전체 허용", formatPermissionOptionLabelKo("전체 허용"))
        assertEquals("읽기 전용", formatPermissionOptionLabelKo("읽기 전용"))
        assertEquals("서버 설정", formatPermissionOptionLabelKo("서버 설정"))
    }

    @Test
    fun fullProjectPermissionIsDecoupledFromReadOnlyAndOfflineState() {
        val fullProject = RegisteredProject("p-full", "Full", autonomy = "full")
        val mode = resolveHomeComposerPermissionMode(selectedProject = fullProject)
        assertEquals("전체 허용", mode?.label)
        assertFalse(mode?.isReadOnly ?: true)

        val offlineHome = HomeUiState(
            activeHost = testHost.copy(scope = MobileScope.MOBILE_READONLY.wire),
            connectionLost = true,
            snapshot = DeskSnapshot(
                serverVersion = "1",
                generatedAt = "2026-12-28T00:00:00Z",
                estop = EstopState(active = false),
                bots = emptyList(),
                approvals = emptyList(),
                rooms = emptyList(),
                boardCards = emptyList(),
                notifications = emptyList(),
                evidence = emptyList(),
                orchestratorSessionId = "sess-1",
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BriefingScreen(
                    home = offlineHome,
                    state = BriefingUiState(sessionId = "sess-1", selectedProjectId = "p-full"),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_765_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = MobileScope.MOBILE_READONLY.wire,
                    projects = listOf(fullProject),
                )
            }
        }
        compose.onNodeWithTag("home-project-target-picker").performClick()
        val note = compose.onNodeWithTag("project-target-permission").fetchSemanticsNode()
        val combined = note.config.getOrNull(SemanticsProperties.Text)?.joinToString { it.text }.orEmpty()
        assertTrue("Expected 전체 허용, got: $combined", combined.contains("실행 권한 · 전체 허용"))
        assertFalse("Must not overwrite with 읽기 전용: $combined", combined.contains("읽기 전용"))
    }

    @Test
    fun fullAllowShieldAppearsOnlyForFullPermission() {
        var permission by mutableStateOf(ChatRunPermission("먼저 묻기", "확인"))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ChatModelPicker(
                    threadId = "s-1",
                    selected = null,
                    enabled = true,
                    onLoad = { Result.success(emptyList()) },
                    onSelect = {},
                    permission = permission,
                )
            }
        }
        for (nonFull in listOf("먼저 묻기", "자동", "읽기 전용")) {
            permission = ChatRunPermission(nonFull, "설명")
            compose.waitForIdle()
            compose.onAllNodesWithTag("composer-model-shield", useUnmergedTree = true).assertCountEquals(0)
        }
        permission = ChatRunPermission("전체 허용", "건너뜀")
        compose.waitForIdle()
        val shieldBounds = compose.onNodeWithTag("composer-model-shield", useUnmergedTree = true)
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        assertEquals(16f, (shieldBounds.right - shieldBounds.left).value, 1f)
    }

    @Test
    fun favoriteControllerRollsBackOnFailurePreservesReasonAndHandlesConcurrentTaps() = runTest {
        val modelA = FavoriteModel("alpha", "a-1")
        val modelB = FavoriteModel("beta", "b-1")
        val gateA = CompletableDeferred<Result<Unit>>()
        val gateB = CompletableDeferred<Result<Unit>>()
        val calls = mutableListOf<WorkspaceEdit.Favorite>()
        val errors = mutableListOf<String>()
        val controller = FavoriteModelsController(
            host = testHost,
            scope = this,
            applyEdit = { _, edit ->
                calls += edit
                if (edit.target == modelA) gateA.await() else gateB.await()
            },
            onSaved = {},
            onFailed = { errors += it },
        )

        controller.toggle(modelA)
        controller.toggle(modelB)
        assertTrue(modelA in controller.shown)
        assertTrue(modelB in controller.shown)

        controller.updateStored(emptySet())
        assertTrue("Background snapshot refresh must not clobber optimistic A", modelA in controller.shown)
        assertTrue("Background snapshot refresh must not clobber optimistic B", modelB in controller.shown)

        gateA.complete(Result.failure(IllegalStateException("권한 부족")))
        gateB.complete(Result.success(Unit))
        advanceUntilIdle()

        assertEquals(2, calls.size)
        assertFalse("Failed toggle must roll back", modelA in controller.shown)
        assertTrue("Succeeded toggle must remain starred", modelB in controller.shown)
        assertEquals(1, errors.size)
        assertTrue(errors.first().contains("권한 부족"))
        assertTrue(controller.lastError?.message?.contains("권한 부족") == true)
    }

    @Test
    fun favoriteSaveFailureShowsSnackbarInsideModelPickerSheet() {
        val model = ChatModelOption("host:alpha", "alpha", "a-1", "Alpha 1", providerLabel = "Alpha")
        var favoriteError by mutableStateOf<FavoriteErrorEvent?>(null)
        val source = FavoriteModelsSource(
            models = emptySet(),
            onToggle = { favoriteError = FavoriteErrorEvent(1L, "즐겨찾기를 저장하지 못했어요 · 서버 거부") },
            lastError = favoriteError,
        )
        compose.setContent {
            val currentSource = FavoriteModelsSource(
                models = source.models,
                onToggle = source.onToggle,
                lastError = favoriteError,
            )
            val snackbar = remember { SnackbarHostState() }
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalFavoriteModels provides currentSource) {
                    ChatModelPickerSheet(
                        result = Result.success(listOf(model)),
                        selected = model,
                        currentModel = null,
                        permission = ChatRunPermission("승인 후 수정", "확인"),
                        refresh = null,
                        retryEnabled = true,
                        snackbar = snackbar,
                        onRetry = {},
                        onSelectModel = {},
                        onSelectEffort = {},
                        onDismiss = {},
                    )
                }
            }
        }
        compose.onNodeWithContentDescription("Alpha 1 즐겨찾기 추가").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("즐겨찾기를 저장하지 못했어요 · 서버 거부").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("즐겨찾기를 저장하지 못했어요 · 서버 거부").assertIsDisplayed()
        compose.onNodeWithContentDescription("선택됨", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = "w800dp-h360dp-xhdpi")
    fun modelPickerLandscapePlacesOptionsToRightOfListAndKeepsZeroModelProviders() {
        val alpha = ChatModelOption("host:alpha", "alpha", "a-1", "Alpha 1", providerLabel = "Alpha")
        val directory = ProviderDirectory(
            persistentListOf(
                ProviderEntry(ProviderId("alpha"), "Alpha", usesLogin = false),
                ProviderEntry(ProviderId("zeta"), "Zeta", usesLogin = false),
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides directory) {
                    Box(Modifier.requiredSize(800.dp, 360.dp)) {
                        ChatModelPickerSheet(
                            result = Result.success(listOf(alpha)),
                            selected = alpha,
                            currentModel = null,
                            permission = ChatRunPermission("승인 후 수정", "확인"),
                            refresh = null,
                            retryEnabled = true,
                            snackbar = remember { SnackbarHostState() },
                            onRetry = {},
                            onSelectModel = {},
                            onSelectEffort = {},
                            onDismiss = {},
                        )
                    }
                }
            }
        }
        val listBounds = compose.onNodeWithTag("model-picker-list").getUnclippedBoundsInRoot()
        val optionsBounds = compose.onNodeWithTag("model-picker-options").getUnclippedBoundsInRoot()
        assertTrue("Landscape options must sit right of list: list=$listBounds options=$optionsBounds", optionsBounds.left >= listBounds.right)
        compose.onNodeWithTag("model-picker-tab-zeta").assertIsDisplayed().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.onNodeWithText("불러온 모델이 없어요").assertExists()
        assertTrue(
            "Landscape list should stay wider than options panel: list=$listBounds options=$optionsBounds",
            (listBounds.right - listBounds.left) > (optionsBounds.right - optionsBounds.left),
        )
        assertEquals("Z", providerRailGlyph("Zeta"))
        assertEquals("?", providerRailGlyph("   "))
        compose.onNodeWithContentDescription("Zeta").assertIsDisplayed()
        compose.onNodeWithText("먼저 묻기").assertIsDisplayed()
    }

    @Test
    fun modelPickerPortraitSpansOptionsFullWidthBelowRail() {
        val alpha = ChatModelOption("host:alpha", "alpha", "a-1", "Alpha 1", providerLabel = "Alpha")
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ChatModelPickerSheet(
                    result = Result.success(listOf(alpha)),
                    selected = alpha,
                    currentModel = null,
                    permission = ChatRunPermission("자동 수정", "자동"),
                    refresh = null,
                    retryEnabled = true,
                    snackbar = remember { SnackbarHostState() },
                    onRetry = {},
                    onSelectModel = {},
                    onSelectEffort = {},
                    onDismiss = {},
                )
            }
        }
        val railBounds = compose.onNodeWithTag("model-picker-rail").getUnclippedBoundsInRoot()
        val listBounds = compose.onNodeWithTag("model-picker-list").getUnclippedBoundsInRoot()
        val optionsBounds = compose.onNodeWithTag("model-picker-options").getUnclippedBoundsInRoot()
        assertTrue("Portrait options must start at rail left: rail=$railBounds options=$optionsBounds", optionsBounds.left <= railBounds.left)
        assertTrue("Portrait options must sit below list: list=$listBounds options=$optionsBounds", optionsBounds.top >= listBounds.bottom)
        compose.onAllNodesWithText("자동").onFirst().assertIsDisplayed()
    }

    @Test
    fun modelPickerSheetRegistersWithNaraSheetController() {
        val controller = NaraSheetController()
        controller.openSheet("existing-sheet")
        var dismissed = false
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalNaraSheetController provides controller) {
                    ChatModelPickerSheet(
                        result = Result.success(emptyList()),
                        selected = null,
                        currentModel = null,
                        permission = null,
                        refresh = null,
                        retryEnabled = true,
                        snackbar = remember { SnackbarHostState() },
                        onRetry = {},
                        onSelectModel = {},
                        onSelectEffort = {},
                        onDismiss = { dismissed = true },
                    )
                }
            }
        }
        compose.onAllNodesWithTag("model-picker-sheet").assertCountEquals(0)
        assertTrue(dismissed)
    }

    @Test
    fun projectEnvModelAndEffortPickerWorksInsideProvideNaraSheetHost() {
        val controller = NaraSheetController()
        val project = RegisteredProject(
            projectId = "p-env",
            name = "Env Project",
            defaultBranch = "main",
            sessions = persistentListOf(
                ProjectSessionSummary(
                    sessionId = "s-env-1",
                    projectId = "p-env",
                    title = "First",
                    status = "idle",
                ),
            ),
        )
        val alphaModel = ChatModelOption(
            accountId = "host:alpha",
            provider = "alpha",
            model = "alpha-1",
            label = "Alpha 1",
            providerLabel = "Alpha",
            efforts = listOf("low", "high"),
            defaultEffort = "low",
        )
        var submitted: WorkspaceEdit.Defaults? = null
        var dismissed = false
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller) {
                    ProjectEditor(
                        form = ProjectForm.ENV,
                        project = project,
                        session = null,
                        writable = true,
                        busy = false,
                        error = null,
                        onModels = { Result.success(listOf(alphaModel)) },
                        loadVision = { Result.success("") },
                        onClose = { dismissed = true },
                        submit = { submitted = it as WorkspaceEdit.Defaults },
                    )
                }
            }
        }
        assertEquals("project-editor:ENV", controller.activeSheetId)
        compose.onNodeWithContentDescription("모델 선택", substring = true)
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithTag("model-picker-sheet").fetchSemanticsNodes().isNotEmpty() &&
                compose.onAllNodesWithText("alpha-1").fetchSemanticsNodes().isNotEmpty()
        }
        assertFalse(dismissed)
        assertEquals("project-editor:ENV", controller.activeSheetId)

        compose.onNodeWithContentDescription("뒤로").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithTag("model-picker-sheet").fetchSemanticsNodes().isEmpty()
        }
        assertFalse(dismissed)
        assertEquals("project-editor:ENV", controller.activeSheetId)

        compose.onNodeWithContentDescription("모델 선택", substring = true)
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("alpha-1").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("alpha-1").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithTag("model-picker-sheet").fetchSemanticsNodes().isEmpty() &&
                compose.onAllNodesWithText("낮음").fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals("project-editor:ENV", controller.activeSheetId)

        compose.onNodeWithContentDescription("생각하는 정도 선택", substring = true)
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("높음").fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals("project-editor:ENV", controller.activeSheetId)
        compose.onNodeWithText("높음").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("저장").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("저장").performSemanticsAction(SemanticsActions.OnClick)
        assertEquals("alpha-1", submitted?.selection?.model)
        assertEquals("high", submitted?.selection?.effort)
        assertTrue(submitted?.changeModel == true)
    }

    @Test
    fun favoriteControllerSerializesRapidTapsUnderSingleFlightApplyAndUpdatesStoredImmediately() = runTest {
        val modelA = FavoriteModel("alpha", "a-1")
        val modelB = FavoriteModel("beta", "b-1")
        val inFlight = AtomicBoolean(false)
        val calls = mutableListOf<WorkspaceEdit.Favorite>()
        val errors = mutableListOf<String>()
        val gateFirst = CompletableDeferred<Result<Unit>>()
        val gateSecond = CompletableDeferred<Result<Unit>>()
        var callIndex = 0
        val controller = FavoriteModelsController(
            host = testHost,
            scope = this,
            applyEdit = { _, edit ->
                if (!inFlight.compareAndSet(false, true)) {
                    Result.failure<Unit>(IllegalStateException("이전 요청을 처리 중입니다."))
                } else {
                    try {
                        calls += edit
                        when (++callIndex) {
                            1 -> gateFirst.await()
                            2 -> gateSecond.await()
                            else -> Result.success(Unit)
                        }
                    } finally {
                        inFlight.set(false)
                    }
                }
            },
            onSaved = {},
            onFailed = { errors += it },
        )

        controller.toggle(modelA)
        controller.toggle(modelB)
        assertTrue(modelA in controller.shown)
        assertTrue(modelB in controller.shown)

        gateFirst.complete(Result.success(Unit))
        gateSecond.complete(Result.success(Unit))
        advanceUntilIdle()

        assertEquals(2, calls.size)
        assertTrue(errors.isEmpty())
        assertTrue(modelA in controller.stored)
        assertTrue(modelB in controller.stored)
        assertTrue(modelA in controller.shown)
        assertTrue(modelB in controller.shown)

        val modelC = FavoriteModel("gamma", "c-1")
        val gateC1 = CompletableDeferred<Result<Unit>>()
        val gateC2 = CompletableDeferred<Result<Unit>>()
        var cAttempt = 0
        val rollbackController = FavoriteModelsController(
            host = testHost,
            scope = this,
            applyEdit = { _, _ ->
                if (++cAttempt == 1) gateC1.await() else gateC2.await()
            },
            onSaved = {},
        )
        rollbackController.toggle(modelC)
        rollbackController.toggle(modelC)
        gateC1.complete(Result.success(Unit))
        advanceUntilIdle()
        assertTrue(modelC in rollbackController.stored)
        assertFalse(modelC in rollbackController.shown)

        gateC2.complete(Result.failure(IllegalStateException("거부")))
        advanceUntilIdle()
        assertTrue(modelC in rollbackController.stored)
        assertTrue(modelC in rollbackController.shown)
    }

    @Test
    fun favoriteControllerUsesUpdatedHostAfterRepairing() {
        val seenHosts = mutableListOf<HostProfile>()
        val workspace = WorkspaceViewModel(
            repository = RecordingFavoriteWorkspace { target, _ ->
                seenHosts += target
                Result.success("ok")
            },
            prefs = DevicePrefs(RuntimeEnvironment.getApplication()),
        )
        val initialHost = testHost.copy(pairedAtEpochMs = 1_000L)
        val repairedHost = testHost.copy(pairedAtEpochMs = 2_000L)
        var activeHost by mutableStateOf(initialHost)
        var source by mutableStateOf<FavoriteModelsSource?>(null)
        compose.setContent {
            source = rememberFavoriteModels(
                host = activeHost,
                stored = emptySet(),
                writable = true,
                workspace = workspace,
                onSaved = {},
            )
        }
        compose.runOnIdle {
            activeHost = repairedHost
        }
        compose.waitForIdle()
        compose.runOnIdle {
            source?.onToggle?.invoke(FavoriteModel("alpha", "a-1"))
        }
        compose.waitUntil(5_000) { seenHosts.isNotEmpty() }
        assertEquals(2_000L, seenHosts.single().pairedAtEpochMs)
    }

    @Test
    fun favoriteControllerCallsBackgroundFailedOnlyWhenPickerClosed() = runTest {
        val modelA = FavoriteModel("alpha", "a-1")
        val modelB = FavoriteModel("beta", "b-1")
        val backgroundErrors = mutableListOf<String>()
        val controller = FavoriteModelsController(
            host = testHost,
            scope = this,
            applyEdit = { _, _ -> Result.failure<Unit>(IllegalStateException("오프라인")) },
            onSaved = {},
            onBackgroundFailed = { backgroundErrors += it },
        )

        controller.onPickerVisibilityChanged(true)
        controller.toggle(modelA)
        advanceUntilIdle()
        assertTrue(backgroundErrors.isEmpty())

        controller.onPickerVisibilityChanged(false)
        controller.toggle(modelB)
        advanceUntilIdle()
        assertEquals(1, backgroundErrors.size)
        assertTrue(backgroundErrors.single().contains("오프라인"))
    }

    @Test
    @Config(qualifiers = "w500dp-h360dp-xhdpi")
    fun modelPickerNarrowLandscapeStaysStacked() {
        val alpha = ChatModelOption("host:alpha", "alpha", "a-1", "Alpha 1", providerLabel = "Alpha")
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.requiredSize(500.dp, 360.dp)) {
                    ChatModelPickerSheet(
                        result = Result.success(listOf(alpha)),
                        selected = alpha,
                        currentModel = null,
                        permission = ChatRunPermission("자동 수정", "자동"),
                        refresh = null,
                        retryEnabled = true,
                        snackbar = remember { SnackbarHostState() },
                        onRetry = {},
                        onSelectModel = {},
                        onSelectEffort = {},
                        onDismiss = {},
                    )
                }
            }
        }
        val railBounds = compose.onNodeWithTag("model-picker-rail").getUnclippedBoundsInRoot()
        val listBounds = compose.onNodeWithTag("model-picker-list").getUnclippedBoundsInRoot()
        val optionsBounds = compose.onNodeWithTag("model-picker-options").getUnclippedBoundsInRoot()
        assertTrue("Narrow landscape options must stay below list: list=$listBounds options=$optionsBounds", optionsBounds.top >= listBounds.bottom)
        assertTrue("Narrow landscape options must start at rail left: rail=$railBounds options=$optionsBounds", optionsBounds.left <= railBounds.left)
    }

    private class RecordingFavoriteWorkspace(
        private val onEdit: suspend (HostProfile, WorkspaceEdit) -> Result<String>,
    ) : Workspace {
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
            Result.failure(UnsupportedOperationException())
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.failure(UnsupportedOperationException())
        override suspend fun vision(host: HostProfile, project: String): Result<String> =
            Result.failure(UnsupportedOperationException())
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = onEdit(host, change)
    }
}
