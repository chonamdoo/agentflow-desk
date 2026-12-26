package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActiveTodoEntry
import com.agentflow.mobile.core.model.ActiveTodoPlan
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ReportedTodoEntry
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.TodoOuterTurnState
import com.agentflow.mobile.core.model.WorkItemActor
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.SessionWorkItemsSection
import com.agentflow.mobile.ui.screens.activeTodoPlanItem
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h900dp-xhdpi")
class SessionTodosBoundaryUiTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun activeTodoPlanDistinguishesNullFromExplicitClearAndPreservesInnerStepsOnTurnClose() {
        var plan by mutableStateOf<ActiveTodoPlan?>(null)
        var outerTurn by mutableStateOf(TodoOuterTurnState.ACTIVE)
        val cleared = ActiveTodoPlan(
            planId = "p-clear",
            rootThreadId = "thr-1",
            generation = 1L,
            planRevision = 2L,
            active = false,
            source = "fallback_mcp",
            turnId = "t-2",
            lastSeq = 10L,
            entries = persistentListOf(),
            rawEntriesEmpty = true,
        )
        val active = ActiveTodoPlan(
            planId = "p-act",
            rootThreadId = "thr-1",
            generation = 1L,
            planRevision = 3L,
            active = true,
            source = "native_tool",
            turnId = "t-3",
            lastSeq = 12L,
            entries = listOf(
                ActiveTodoEntry("e1", "계약 확인", ReportedTodoStatus.COMPLETED),
                ActiveTodoEntry("e2", "구현 중", ReportedTodoStatus.IN_PROGRESS),
                ActiveTodoEntry("e3", "테스트 대기", ReportedTodoStatus.PENDING),
            ).toImmutableList(),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                LazyColumn {
                    activeTodoPlanItem(plan = plan, outerTurnState = outerTurn, onOpenList = {})
                }
            }
        }

        compose.onAllNodesWithTag("reported_todo_card").assertCountEquals(0)
        compose.onAllNodesWithTag("active_todo_plan_cleared").assertCountEquals(0)

        compose.runOnIdle { plan = cleared }
        compose.onNodeWithTag("active_todo_plan_cleared").assertExists()
        compose.onNodeWithText("AI 계획이 비워졌어요").assertExists()

        compose.runOnIdle {
            plan = active
            outerTurn = TodoOuterTurnState.INTERRUPTED
        }
        compose.onNodeWithTag("active_todo_outer_turn_badge").assertExists()
        compose.onNodeWithText("턴 중단").assertExists()
        compose.onNodeWithTag("reported_todo_row_1").assert(
            SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "진행 중"),
        )
        compose.onNodeWithTag("reported_todo_row_2").assert(
            SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, "대기"),
        )
    }

    @Test
    fun workItemRowDisplaysProtectionMetadataWithoutSynthesizingRunDone() {
        val item = SessionWorkItem(
            id = "wi-1",
            sessionId = "s-1",
            title = "릴리스 점검",
            status = SessionWorkItemStatus.IN_PROGRESS,
            revision = 4L,
            pinned = true,
            humanProtected = true,
            lastEditor = WorkItemActor.HUMAN,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                SessionWorkItemsSection(
                    sessionId = "s-1",
                    state = SessionWorkItemsUiState(
                        items = persistentListOf(item),
                        isRunDoneTruth = false,
                    ),
                    canEdit = true,
                    lockReason = null,
                    actions = SessionWorkItemsActions(),
                )
            }
        }
        compose.onNodeWithText("r4").assertExists()
        compose.onNodeWithText("고정").assertExists()
        compose.onNodeWithText("사용자 보호").assertExists()
        compose.onNodeWithText("최근 편집:사용자").assertExists()
        compose.onNodeWithText("완료 판정(run.done) · 보고 TODO · 봇 B2 체크리스트와 분리됨").assertExists()
    }

    @Test
    fun projectSessionScreenPrefersActiveTodoPlanOverLegacyReportedTodo() {
        val legacy = ReportedTodoList(
            itemId = "legacy-1",
            todos = persistentListOf(
                ReportedTodoEntry("레거시 항목 1", ReportedTodoStatus.COMPLETED),
                ReportedTodoEntry("레거시 항목 2", ReportedTodoStatus.PENDING),
            ),
        )
        val active = ActiveTodoPlan(
            planId = "p-act",
            rootThreadId = "thr-1",
            generation = 1L,
            planRevision = 2L,
            active = true,
            source = "native_tool",
            turnId = "t-2",
            lastSeq = 9L,
            entries = persistentListOf(ActiveTodoEntry("e1", "신규 계획 항목", ReportedTodoStatus.IN_PROGRESS)),
        )
        val cleared = ActiveTodoPlan(
            planId = "p-clear",
            rootThreadId = "thr-1",
            generation = 1L,
            planRevision = 3L,
            active = true,
            source = "native_tool",
            turnId = "t-3",
            lastSeq = 12L,
            entries = persistentListOf(),
            rawEntriesEmpty = true,
        )
        var screenState by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "s-1",
                projectName = "프로젝트",
                session = ProjectSessionSummary("s-1", "p1", "세션", "idle"),
                messages = persistentListOf(
                    ProjectSessionMessage("m-1", BotChatRole.ASSISTANT, "계획을 갱신했습니다."),
                ),
                reportedTodo = legacy,
                activeTodoPlan = active,
                activeTodoPlanOuterTurnState = TodoOuterTurnState.INTERRUPTED,
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = screenState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("신규 계획 항목").assertExists()
        compose.onNodeWithText("턴 중단").assertExists()
        compose.onNodeWithText("진행 현황 · 0건 끝남").assertExists()
        compose.onAllNodesWithTag("reported_todo_card").assertCountEquals(1)

        compose.runOnIdle {
            screenState = screenState.copy(
                session = ProjectSessionSummary("s-1", "p1", "세션", "stopped"),
                activeTodoPlanOuterTurnState = null,
            )
        }
        compose.onNodeWithText("턴 중단").assertExists()

        compose.runOnIdle {
            screenState = screenState.copy(
                session = ProjectSessionSummary("s-1", "p1", "세션", "failed"),
                activeTodoPlanOuterTurnState = null,
            )
        }
        compose.onNodeWithText("턴 중단").assertExists()

        compose.runOnIdle {
            screenState = screenState.copy(
                session = ProjectSessionSummary("s-1", "p1", "세션", "idle"),
                liveProgressLabel = "도구 실행 중",
                activeTodoPlanOuterTurnState = null,
            )
        }
        compose.onAllNodesWithTag("active_todo_plan_outer_turn_badge").assertCountEquals(0)

        compose.runOnIdle {
            screenState = screenState.copy(
                liveProgressLabel = null,
                activeTodoPlan = cleared,
            )
        }
        compose.onNodeWithTag("active_todo_plan_cleared").assertExists()
        compose.onAllNodesWithTag("reported_todo_card").assertCountEquals(0)
        compose.onNodeWithText("진행 현황 · 1건 끝남").assertDoesNotExist()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h800dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureProjectSessionScreenAt320dpLightAndDark() {
        val outDir = File(System.getProperty("af.evidence.dir") ?: "build/reports/screenshots/session-todos")
        var darkTheme by mutableStateOf(false)
        var currentPlan by mutableStateOf<ActiveTodoPlan?>(
            ActiveTodoPlan(
                planId = "p-act",
                rootThreadId = "thr-1",
                generation = 1L,
                planRevision = 4L,
                active = true,
                source = "native_tool",
                turnId = "t-8",
                lastSeq = 39L,
                entries = listOf(
                    ActiveTodoEntry("e1", "계약 읽기", ReportedTodoStatus.COMPLETED),
                    ActiveTodoEntry("e2", "화면 배선 점검", ReportedTodoStatus.IN_PROGRESS),
                ).toImmutableList(),
            ),
        )
        val clearedPlan = ActiveTodoPlan(
            planId = "p-clear",
            rootThreadId = "thr-1",
            generation = 1L,
            planRevision = 5L,
            active = true,
            source = "fallback_mcp",
            turnId = "t-9",
            lastSeq = 42L,
            entries = persistentListOf(),
            rawEntriesEmpty = true,
        )
        val protectedItem = SessionWorkItem(
            id = "wi-1",
            sessionId = "s-1",
            title = "릴리스 전 최종 점검",
            status = SessionWorkItemStatus.IN_PROGRESS,
            revision = 4L,
            pinned = true,
            humanProtected = true,
            lastEditor = WorkItemActor.HUMAN,
        )
        var hostView: View? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        projectName = "프로젝트",
                        session = ProjectSessionSummary("s-1", "p1", "세션", "idle"),
                        messages = persistentListOf(
                            ProjectSessionMessage("m-1", BotChatRole.ASSISTANT, "작업 단계를 정리했습니다."),
                        ),
                        activeTodoPlan = currentPlan,
                        activeTodoPlanOuterTurnState = TodoOuterTurnState.INTERRUPTED,
                        workItems = SessionWorkItemsUiState(
                            items = persistentListOf(protectedItem),
                            isLoadedOnce = true,
                        ),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
        savePng(renderView { hostView }, File(outDir, "session-active-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "session-active-dark-320.png"))
        compose.runOnIdle {
            darkTheme = false
            currentPlan = clearedPlan
        }
        savePng(renderView { hostView }, File(outDir, "session-cleared-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        savePng(renderView { hostView }, File(outDir, "session-cleared-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        compose.waitForIdle()
        val view = requireNotNull(provider())
        val width = view.width.coerceAtLeast(1)
        val height = view.height.coerceAtLeast(1)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        view.draw(canvas)
        return bitmap
    }

    private fun savePng(bitmap: Bitmap, target: File) {
        target.parentFile?.mkdirs()
        FileOutputStream(target).use { out ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
        }
    }
}
