package com.agentflow.mobile

import android.graphics.Bitmap
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.BudgetLevel
import com.agentflow.mobile.core.model.BudgetRow
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ComposerUsage
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.LimitLevel
import com.agentflow.mobile.core.model.LimitWindowRow
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDiffLine
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.DiffMode
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.mvi.PairingFailure
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.DeskGeneralSettings
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.PairingFailureReason
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.push.approvalAlertWording
import com.agentflow.mobile.ui.components.ComposerContextButton
import com.agentflow.mobile.ui.components.ComposerUsageSource
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.ui.screens.GeneralServerSettingsSection
import com.agentflow.mobile.ui.screens.GlobalHaltScreen
import com.agentflow.mobile.ui.screens.LimitNoticeDialog
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingScreen
import com.agentflow.mobile.ui.screens.SettingsIndex
import com.agentflow.mobile.ui.screens.SettingsPage
import com.agentflow.mobile.ui.screens.UsageScreen
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class NaraToolsUsageSettingsTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun usageScreenShowsActualValuesForLimitedAndExceededWithoutFetchErrorCopy() {
        var retried = 0
        var state by mutableStateOf<Loadable<UsageSnapshot>>(Loadable.Failed("timeout"))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                UsageScreen(
                    state = state,
                    nowMs = 1_765_000_000_000L,
                    onRetry = { retried += 1 },
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("값을 받지 못했어요").assertIsDisplayed()
        compose.onAllNodesWithText("$0.00").assertCountEquals(0)
        compose.onNodeWithText("다시 시도").performClick()
        compose.runOnIdle { assertEquals(1, retried) }

        state = Loadable.Loaded(
            UsageSnapshot(
                rangeLabel = "최근 7일",
                timezone = "Asia/Seoul",
                totalCostUsd = 15.0,
                perDayUsd = 2.1,
                estimatedCostUsd = 15.0,
                billingLabel = "구독",
                isApiEquivalent = true,
                dailyCostUsd = listOf(1.0, 2.5, 1.8),
                dailyLabels = listOf("월", "화", "수"),
                windows = listOf(
                    LimitWindowRow(
                        label = "5시간 한도",
                        usedPercent = 100,
                        level = LimitLevel.LIMITED,
                        resetsAtEpochMs = 1_765_003_600_000L,
                        stale = false,
                        key = "primary",
                        measuredAtEpochMs = 1_764_999_820_000L,
                    ),
                    LimitWindowRow(
                        label = "주간 한도",
                        usedPercent = 65,
                        level = LimitLevel.OK,
                        resetsAtEpochMs = 1_765_000_000_000L + (2 * 24 + 11) * 3_600_000L,
                        stale = false,
                        key = "weekly",
                        measuredAtEpochMs = 0L,
                    ),
                ),
                budgets = listOf(
                    BudgetRow(
                        label = "일일 알림",
                        periodLabel = "오늘",
                        warnAtPercent = 80,
                        level = BudgetLevel.EXCEEDED,
                        spentUsd = 15.0,
                        limitUsd = 10.0,
                    ),
                ),
            ),
        )
        compose.onAllNodesWithText("값을 받지 못했어요").assertCountEquals(0)
        compose.onNodeWithText("5시간 한도").assertIsDisplayed()
        compose.onNodeWithText("0% 남음").assertIsDisplayed()
        compose.onNodeWithText("1시간 0분 뒤 초기화").assertIsDisplayed()
        compose.onNodeWithText("3분 전 확인").assertIsDisplayed()
        compose.onAllNodesWithText(" 확인").assertCountEquals(0)
        compose.onAllNodesWithText("한도 도달").assertCountEquals(1)
        compose.onNode(hasScrollAction()).performScrollToNode(hasText("35% 남음"))
        compose.onNodeWithText("2일 11시간 뒤 초기화").assertIsDisplayed()
        compose.onAllNodesWithText("% 사용", substring = true).assertCountEquals(0)
        compose.onNode(hasScrollAction()).performScrollToNode(hasText("한도 초과"))
        compose.onNodeWithText("한도 초과").assertIsDisplayed()
        compose.onNodeWithText("$15.00 / $10.00 · $0.00 남음").assertIsDisplayed()
        compose.onAllNodesWithTag("nara-num-track-critical").assertCountEquals(2)
        compose.onNode(hasScrollAction()).performScrollToNode(hasText(NaraPhoneLock.DESKTOP_ONLY_NOTICE))
        compose.onNodeWithText(NaraPhoneLock.DESKTOP_ONLY_NOTICE).assertIsDisplayed()
    }

    @Test
    fun evidenceScreensUseNaraRowsViewAndSingleReconnectionNote() {
        var openedSessionId: String? = null
        var openedRunId: String? = null
        var reconnected = 0
        var expired by mutableStateOf(false)
        val project = RegisteredProject(
            projectId = "p-1",
            name = "Nara",
            path = "/repo/nara",
            sessions = persistentListOf(
                ProjectSessionSummary(
                    sessionId = "s-1",
                    projectId = "p-1",
                    title = "작업 도구 정리",
                    status = "idle",
                    provider = "claude",
                ),
            ),
        )
        val target = EvidenceTarget(
            runId = "r-1",
            projectId = "p-1",
            title = "Diff 확인 작업",
            cardState = CardState.NEEDS_YOU,
            sessionId = "s-1",
            headSha = "abc1234567",
            actions = emptyList(),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                EvidenceListScreen(
                    title = "프로젝트",
                    targets = listOf(target),
                    connected = true,
                    authExpired = expired,
                    onOpenPairing = { reconnected += 1 },
                    onOpen = { openedRunId = it.runId },
                    projects = listOf(project),
                    onOpenSession = { session, _ -> openedSessionId = session.sessionId },
                )
            }
        }
        compose.onNodeWithText("작업 도구 정리").performClick()
        compose.onNodeWithText("Diff 확인 작업").performClick()
        compose.onAllNodesWithText("등록된 프로젝트와 대화 · 작업 결과를 봅니다.").assertCountEquals(0)
        compose.runOnIdle {
            assertEquals("s-1", openedSessionId)
            assertEquals("r-1", openedRunId)
        }
        expired = true
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(1)
        compose.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.runOnIdle { assertEquals(1, reconnected) }
    }

    @Test
    fun evidenceDetailTogglesDiffModeAndOpensFullScreenVisualOverlay() {
        var mode by mutableStateOf(DiffMode.UNIFIED)
        val target = EvidenceTarget(
            runId = "r-1",
            projectId = "p-1",
            title = "Diff 보기",
            cardState = CardState.MERGED,
            sessionId = null,
            headSha = "deadbeef",
            actions = emptyList(),
        )
        val file = RunDiffFile(
            path = "src/Main.kt",
            additions = 1,
            deletions = 0,
            lines = listOf(RunDiffLine(kind = DiffLineKind.ADD, lineNumber = 1, content = "val ok = true")),
        )
        val visual = VisualEvidence(
            evidenceId = "ev-1",
            artifactId = "art-1",
            kindLabel = "스크린샷",
            sha256 = "abc123",
            capturedAt = "2026-12-26",
        )
        val bitmap = Bitmap.createBitmap(32, 32, Bitmap.Config.ARGB_8888).asImageBitmap()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                EvidenceDetailScreen(
                    target = target,
                    unlocked = true,
                    state = EvidenceViewModel.State(
                        mode = mode,
                        detail = Loadable.Loaded(
                            EvidenceDetail(
                                target = target,
                                files = listOf(file),
                                visual = listOf(visual),
                                runDone = null,
                                diffUnavailableReason = null,
                            ),
                        ),
                        images = mapOf("art-1" to EvidenceViewModel.ImageState.Loaded(bitmap, "abc123")),
                    ),
                    onUnlock = {},
                    onSetMode = { mode = it },
                    onAct = { _, _ -> },
                    onLoadImage = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithTag("nara-part-view").assertIsDisplayed()
        compose.onNodeWithText("Split").performClick()
        compose.runOnIdle { assertEquals(DiffMode.SPLIT, mode) }
        compose.onAllNodes(hasScrollAction()).onFirst().performScrollToNode(hasText("크게 보기"))
        compose.onNodeWithText("크게 보기").performClick()
        compose.onNodeWithTag("nara-part-overlay").assertIsDisplayed()
        compose.onNode(hasContentDescription("뒤로") and hasAnyAncestor(hasTestTag("nara-part-overlay"))).performClick()
        compose.onAllNodesWithTag("nara-part-overlay").assertCountEquals(0)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w740dp-h320dp-xhdpi")
    fun composerContextButtonScrollsInLandscapeInsideSingleSlotNaraSheet() {
        val controller = NaraSheetController()
        val source = ComposerUsageSource("h-1", "http://127.0.0.1:4317", 1L) {
            Result.success(ComposerUsage(used = 40000, remaining = 60000, capacity = 100000, percent = 40.0, model = "m-1", compactionOwner = "desk"))
        }
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProvideNaraSheetHost(controller = controller) {
                    ComposerContextButton(source = source, id = "s-1", busy = false)
                }
            }
        }
        compose.onNodeWithTag("composer-usage").performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithText("조기 압축 주체  Nara 직접 관리").assertExists()
        compose.runOnIdle {
            assertTrue(controller.hasActiveSheet)
            assertTrue(controller.handleBack())
            assertFalse(controller.hasActiveSheet)
        }
    }

    @Test
    fun accountFailoverAlertsUseSingleSlotControllerAndHandleBack() {
        val controller = NaraSheetController()
        val providers = ProviderDirectory(persistentListOf(ProviderEntry(ProviderId("claude"), "Claude", usesLogin = true)))
        val uiState = AccountFailoverUiState(
            slices = persistentListOf(
                com.agentflow.mobile.core.model.ProviderFailoverSlice(
                    provider = ProviderId("claude"),
                    providerName = "Claude",
                    usesLogin = true,
                    availableAccounts = persistentListOf(
                        ProviderAccountItem("c1", ProviderId("claude"), "계정 1", "subscription_cli", true, 0, remainingPercent = 50, verificationState = "verified", providerName = "Claude"),
                    ),
                ),
            ),
            allowConversationAccountSwitch = true,
        )
        var dismissed = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    LimitNoticeDialog(
                        notice = DeskRealtimeEvent.ProviderLimitReached(
                            sessionId = "s-1",
                            projectId = "p-1",
                            provider = "claude",
                            model = null,
                            accountId = "c1",
                            accountLabel = "계정 1",
                            resetsAt = "12:00",
                            allBackupsLimited = false,
                            recommendedBackupAccountId = null,
                            recommendedBackupAccountLabel = null,
                            message = "limit reached",
                            lastPrompt = null,
                            timestampEpochMs = 1_765_000_000_000L,
                        ),
                        providers = providers,
                        onOpenSettings = {},
                        onDismiss = { dismissed += 1 },
                    )
                    AccountFailoverSectionPanel(
                        stateProvider = { uiState },
                        onRetryLoad = {},
                        hostName = "Desk",
                        canSwitchConversationAccount = true,
                        onSelectConversationAccount = {},
                    )
                }
            }
        }
        compose.onAllNodesWithTag("nara-part-alert").assertCountEquals(1)
        compose.onNodeWithTag("connected-account-detail-claude-c1").performClick()
        compose.onAllNodesWithTag("nara-part-alert").assertCountEquals(1)
        compose.runOnIdle {
            assertTrue(controller.handleBack())
            assertEquals(1, dismissed)
        }
    }

    @Test
    fun globalHaltStopButtonConfirmsViaNaraAlertBeforeEngaging() {
        val controller = NaraSheetController()
        var engaged = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    GlobalHaltScreen(
                        state = GlobalHaltUiState(estop = EstopState(active = false)),
                        connected = true,
                        onEngage = { engaged += 1 },
                        onConfirmStepOne = {},
                        onRequestBiometricRelease = {},
                        onResetRelease = {},
                        onBack = {},
                    )
                }
            }
        }
        compose.onNodeWithTag("nara-part-stop").performClick()
        compose.onNodeWithTag("nara-part-alert").assertIsDisplayed()
        compose.runOnIdle { assertEquals(0, engaged) }
        compose.onNodeWithText("멈추기").performClick()
        compose.runOnIdle { assertEquals(1, engaged) }
    }

    @Test
    fun pairingFailureUsesNaraNoteAndPushDisabledWordingIsAccurate() {
        var restarted = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(320.dp).height(740.dp)) {
                    PairingScreen(
                        state = ConnectionUiState(
                            pairingStep = PairingStep.FAILED,
                            pairingFailure = PairingFailure(PairingFailureReason.TICKET_EXPIRED, "코드가 만료되었습니다"),
                        ),
                        actions = PairingActions(
                            onUpdateInput = {},
                            onStage = {},
                            onConfirmQrSummary = {},
                            onCodesMatch = {},
                            onCodesDiffer = {},
                            onConnect = {},
                            onFinishPermissions = {},
                            onRestart = { restarted += 1 },
                            onRetry = {},
                            onUpdateManualName = {},
                            onUpdateManualHost = {},
                            onUpdateManualToken = {},
                            onSubmitManual = {},
                            onClose = {},
                            onLoadDevices = {},
                            onRevokeCurrentDevice = {},
                            onRegisterBiometric = {},
                        ),
                        devices = Loadable.Idle,
                        nowMs = 1_765_000_000_000L,
                    )
                }
            }
        }
        compose.onNodeWithTag("nara-part-note").assertIsDisplayed()
        compose.onNodeWithText("새 QR 읽기").performClick()
        compose.runOnIdle { assertEquals(1, restarted) }
        assertTrue(approvalAlertWording(pushEnabled = false).contains("오지 않습니다"))
        assertFalse(approvalAlertWording(pushEnabled = true).contains("오지 않습니다"))
        assertFalse(DevicePrefsState().isQuietNow(java.time.LocalTime.of(12, 0)))
    }

    @Test
    fun pairingOtherFailureOmitsDuplicateHeadlineInNaraNote() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).height(740.dp)) {
                    PairingScreen(
                        state = ConnectionUiState(
                            pairingStep = PairingStep.FAILED,
                            pairingFailure = PairingFailure(PairingFailureReason.OTHER, "Mac의 환경 ID를 확인하지 못했습니다"),
                        ),
                        actions = PairingActions(
                            onUpdateInput = {},
                            onStage = {},
                            onConfirmQrSummary = {},
                            onCodesMatch = {},
                            onCodesDiffer = {},
                            onConnect = {},
                            onFinishPermissions = {},
                            onRestart = {},
                            onRetry = {},
                            onUpdateManualName = {},
                            onUpdateManualHost = {},
                            onUpdateManualToken = {},
                            onSubmitManual = {},
                            onClose = {},
                            onLoadDevices = {},
                            onRevokeCurrentDevice = {},
                            onRegisterBiometric = {},
                        ),
                        devices = Loadable.Idle,
                        nowMs = 1_765_000_000_000L,
                    )
                }
            }
        }
        compose.onNodeWithText("연결하지 못했습니다").assertIsDisplayed()
        compose.onAllNodesWithText("연결하지 못했어요").assertCountEquals(0)
        compose.onNodeWithTag("nara-part-note").assertIsDisplayed()
        compose.onNodeWithText("Mac의 환경 ID를 확인하지 못했습니다").assertIsDisplayed()
    }

    @Test
    fun budgetDialogDismissWhileSavingClosesSheetAndPreservesFailureNote() {
        val controller = NaraSheetController()
        val deferred = CompletableDeferred<Result<String>>()
        var started = false
        val snapshot = UsageSnapshot(
            rangeLabel = "오늘",
            timezone = "Asia/Seoul",
            billingLabel = "구독",
            isApiEquivalent = false,
            totalCostUsd = 1.0,
            perDayUsd = 1.0,
            estimatedCostUsd = 1.0,
            dailyCostUsd = emptyList(),
            dailyLabels = emptyList(),
            windows = emptyList(),
            budgets = emptyList(),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    UsageScreen(
                        state = Loadable.Loaded(snapshot),
                        nowMs = 1_765_000_000_000L,
                        onRetry = {},
                        onBack = {},
                        onBudget = {
                            started = true
                            deferred.await()
                        },
                    )
                }
            }
        }
        compose.onNode(hasScrollAction()).performScrollToNode(hasText("예산 알림"))
        compose.onNodeWithText("예산 알림").performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNodeWithText("한도 (USD)").performTextInput("50")
        compose.waitForIdle()
        compose.onNode(hasText("저장") and hasAnyAncestor(hasTestTag("nara-part-sheet")))
            .assertIsEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) {
            started && compose.onAllNodesWithText("저장 중").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNode(hasContentDescription("닫기") and hasAnyAncestor(hasTestTag("nara-part-sheet")))
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.onAllNodesWithTag("nara-part-sheet").assertCountEquals(0)
        compose.runOnIdle {
            assertFalse(controller.hasActiveSheet)
            assertFalse(controller.handleBack())
            deferred.complete(Result.failure(IllegalStateException("서버 저장 실패")))
        }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("예산 알림을 저장하지 못했어요").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("예산 알림을 저장하지 못했어요").assertIsDisplayed()
        compose.onNodeWithText("서버 저장 실패").assertIsDisplayed()
    }

    @Test
    fun limitNoticeDialogWaitsForActiveAlertAndThenDisplays() {
        val controller = NaraSheetController()
        controller.openAlert(
            NaraAlertSpec(
                title = "기존 알림",
                body = "먼저 열린 알림",
                confirmLabel = "확인",
                onConfirm = {},
            ),
        )
        val providers = ProviderDirectory(persistentListOf(ProviderEntry(ProviderId("claude"), "Claude", usesLogin = true)))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    LimitNoticeDialog(
                        notice = DeskRealtimeEvent.ProviderLimitReached(
                            sessionId = "s-1",
                            projectId = "p-1",
                            provider = "claude",
                            model = null,
                            accountId = "c1",
                            accountLabel = "계정 1",
                            resetsAt = "12:00",
                            allBackupsLimited = false,
                            recommendedBackupAccountId = null,
                            recommendedBackupAccountLabel = null,
                            message = "limit reached",
                            lastPrompt = null,
                            timestampEpochMs = 1_765_000_000_000L,
                        ),
                        providers = providers,
                        onOpenSettings = {},
                        onDismiss = {},
                    )
                }
            }
        }
        compose.onNodeWithText("기존 알림").assertIsDisplayed()
        compose.runOnIdle { controller.dismissAlert() }
        compose.waitForIdle()
        compose.onNodeWithText("Claude 구독 한도에 도달했습니다").assertIsDisplayed()
    }

    @Test
    fun generalServerSettingsShowsDesktopOnlyNoticeForUnknownPresetWhenReadOnly() {
        val host = HostProfile(
            id = "desk",
            displayName = "Desk",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val fakeWorkspace = object : Workspace {
            override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
                Result.failure(UnsupportedOperationException())
            override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.success(emptyList())
            override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(emptyList())
            override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(emptyList())
            override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
            override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(emptyList())
            override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
            override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
            override suspend fun generalSettings(host: HostProfile): Result<DeskGeneralSettings> =
                Result.success(DeskGeneralSettings(responseStylePreset = "future_unknown", responseStyleCustomText = "", autoCompactThresholdPercent = 80))
            override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
                Result.success(WorkspacePage(emptyList(), null))
            override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
                Result.success(WorkspacePage(emptyList(), null))
            override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
            override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> =
                Result.failure(UnsupportedOperationException())
        }
        val vm = WorkspaceViewModel(fakeWorkspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                GeneralServerSettingsSection(
                    host = host,
                    workspace = vm,
                    writable = false,
                    reachable = true,
                )
            }
        }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("80%").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("대화 압축").assertIsDisplayed()
        compose.onNodeWithText("80%").assertIsDisplayed()
        compose.onNodeWithText(NaraPhoneLock.DESKTOP_ONLY_NOTICE).assertIsDisplayed()
        compose.onAllNodesWithText("답변 말투").assertCountEquals(0)
    }

    @Test
    fun settingsIndexShowsFullModelsSubtitleAt320dp() {
        var opened: SettingsPage? = null
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                SettingsIndex(query = "", update = {}, onClose = {}, open = { opened = it })
            }
        }
        compose.onNode(hasScrollAction()).performScrollToNode(hasText("모델 · 계정"))
        compose.onNodeWithText("모델 · 계정").assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(SettingsPage.MODELS, opened) }
    }

    @Test
    fun limitNoticeDialogDisposeDoesNotDismissAndReplacesWithNextNotice() {
        val controller = NaraSheetController()
        val providers = ProviderDirectory(
            persistentListOf(
                ProviderEntry(ProviderId("claude"), "Claude", usesLogin = true),
                ProviderEntry(ProviderId("codex"), "Codex", usesLogin = true),
            ),
        )
        val first = DeskRealtimeEvent.ProviderLimitReached(
            sessionId = "s-1",
            projectId = "p-1",
            provider = "claude",
            model = null,
            accountId = "c1",
            accountLabel = "계정 1",
            resetsAt = "12:00",
            allBackupsLimited = false,
            recommendedBackupAccountId = null,
            recommendedBackupAccountLabel = null,
            message = "first limit",
            lastPrompt = null,
            timestampEpochMs = 1_765_000_000_000L,
        )
        val second = first.copy(
            sessionId = "s-2",
            provider = "codex",
            accountId = "x1",
            accountLabel = "계정 2",
            message = "second limit",
        )
        var showDialog by mutableStateOf(true)
        var currentNotice by mutableStateOf(first)
        var firstDismissed = 0
        var secondDismissed = 0

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    if (showDialog) {
                        LimitNoticeDialog(
                            notice = currentNotice,
                            providers = providers,
                            onOpenSettings = {},
                            onDismiss = {
                                if (currentNotice.provider == "claude") firstDismissed += 1 else secondDismissed += 1
                            },
                        )
                    }
                }
            }
        }

        compose.onNodeWithText("Claude 구독 한도에 도달했습니다").assertIsDisplayed()
        compose.runOnIdle { currentNotice = second }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("Codex 구독 한도에 도달했습니다").fetchSemanticsNodes().isNotEmpty()
        }
        compose.runOnIdle {
            assertEquals(0, firstDismissed)
            assertEquals(0, secondDismissed)
            showDialog = false
        }
        compose.waitForIdle()
        compose.runOnIdle {
            assertEquals(0, firstDismissed)
            assertEquals(0, secondDismissed)
            assertTrue(controller.activeAlert == null)
            showDialog = true
        }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("Codex 구독 한도에 도달했습니다").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("닫기").performClick()
        compose.runOnIdle {
            assertEquals(0, firstDismissed)
            assertEquals(1, secondDismissed)
        }
    }

    @Test
    fun generalServerSettingsSaveSurvivesLeavingScreen() {
        val controller = NaraSheetController()
        val host = HostProfile(
            id = "desk",
            displayName = "Desk",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val deferred = CompletableDeferred<Result<String>>()
        var editStarted = false
        var editCancelled = false
        var editCompleted = false
        val fakeWorkspace = object : Workspace {
            override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
                Result.failure(UnsupportedOperationException())
            override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = Result.success(emptyList())
            override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = Result.success(emptyList())
            override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = Result.success(emptyList())
            override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = Result.success(emptyList())
            override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = Result.success(emptyList())
            override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = Result.success(emptyList())
            override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
            override suspend fun generalSettings(host: HostProfile): Result<DeskGeneralSettings> =
                Result.success(DeskGeneralSettings(responseStylePreset = "concise", responseStyleCustomText = "", autoCompactThresholdPercent = 80))
            override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
                Result.success(WorkspacePage(emptyList(), null))
            override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
                Result.success(WorkspacePage(emptyList(), null))
            override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
            override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> {
                editStarted = true
                return try {
                    deferred.await().also { editCompleted = true }
                } catch (err: kotlinx.coroutines.CancellationException) {
                    editCancelled = true
                    throw err
                }
            }
        }
        val vm = WorkspaceViewModel(fakeWorkspace, DevicePrefs(RuntimeEnvironment.getApplication()))
        var showSection by mutableStateOf(true)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    if (showSection) {
                        GeneralServerSettingsSection(
                            host = host,
                            workspace = vm,
                            writable = true,
                            reachable = true,
                        )
                    }
                }
            }
        }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("80%").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("대화 압축").performClick()
        compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
        compose.onNode(hasText("70%") and hasAnyAncestor(hasTestTag("nara-part-sheet"))).performClick()
        compose.onNode(hasText("저장") and hasAnyAncestor(hasTestTag("nara-part-sheet")))
            .assertIsEnabled()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(timeoutMillis = 5_000) { editStarted }
        compose.runOnIdle { showSection = false }
        compose.waitForIdle()
        compose.runOnIdle { deferred.complete(Result.success("ok")) }
        compose.waitUntil(timeoutMillis = 5_000) { editCompleted }
        compose.runOnIdle {
            assertFalse(editCancelled)
            assertTrue(editCompleted)
        }
    }
}
