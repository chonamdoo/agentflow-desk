package com.agentflow.mobile

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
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
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.WorkItemActor
import com.agentflow.mobile.core.model.TodoOuterTurnState
import com.agentflow.mobile.ui.screens.SessionWorkItemsSection
import com.agentflow.mobile.ui.screens.activeTodoPlanItem
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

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
}
