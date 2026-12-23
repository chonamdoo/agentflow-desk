package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.viewmodel.BotParityUiState
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class BotMemoryEditorSheetTest {
    @get:Rule
    val compose = createComposeRule()

    private val written = BotMemoryDraft(title = "환불 규칙", body = "일주일 안에만 받는다")
    private var ui by mutableStateOf(BotParityUiState())
    private var saved = 0

    private fun show(saving: Boolean = false) {
        ui = BotParityUiState(hostId = "h1", botId = "b1", writable = true, memoryDraft = written, mutatingMemory = saving)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                BotParitySection(
                    state = ui,
                    onRefresh = {},
                    onOpenPage = {},
                    onClosePage = {},
                    onRevokePage = {},
                    onConfirmDashboard = {},
                    onEditMemoryDraft = { ui = ui.copy(memoryDraft = it) },
                    onSaveMemoryDraft = { saved++ },
                    onApproveMemory = {},
                    onForgetMemory = {},
                    onToggleChecklistItem = { _, _, _ -> },
                )
            }
        }
    }

    @Test
    fun aSwipeDoesNotThrowAwayTheWords() {
        show()
        compose.onNodeWithTag("bot-memory-sheet").performTouchInput { swipeDown() }
        compose.waitForIdle()
        assertEquals(written, ui.memoryDraft)
        compose.onNodeWithText("환불 규칙").assertExists()
    }

    @Test
    fun savingAndClosingWorkAsBefore() {
        show()
        compose.onNodeWithText("기억 추가").assertExists()
        compose.onNodeWithText("저장").performClick()
        assertEquals(1, saved)
        compose.onNodeWithText("닫기").performClick()
        assertEquals(null, ui.memoryDraft)
    }

    @Test
    fun nothingCanBePressedWhileSaving() {
        show(saving = true)
        compose.onNodeWithText("저장 중").assertIsNotEnabled()
        compose.onNodeWithText("닫기").assertIsNotEnabled()
    }
}
