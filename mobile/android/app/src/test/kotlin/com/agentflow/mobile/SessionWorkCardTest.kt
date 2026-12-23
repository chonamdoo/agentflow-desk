package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.SessionWorkRow
import com.agentflow.mobile.ui.screens.SessionMessageRow
import com.agentflow.mobile.ui.screens.SessionWorkMessage
import kotlinx.collections.immutable.persistentListOf
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SessionWorkCardTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(message: ProjectSessionMessage) = compose.setContent {
        val density = LocalDensity.current
        CompositionLocalProvider(LocalDensity provides Density(density.density, fontScale = 2f)) {
            AgentFlowTheme {
                SessionWorkMessage(message) { SessionMessageRow(message, onChoiceSubmit = null) }
            }
        }
    }

    @Test
    fun workStaysFoldedAndOpensOneStepAtATime() {
        show(
            ProjectSessionMessage(
                messageId = "a1",
                role = BotChatRole.ASSISTANT,
                content = "끝났어요",
                work = persistentListOf(
                    SessionWorkRow(rowId = "c1", title = "명령 실행", status = "실패", summary = "ls", detail = "긴 출력", isFailed = true),
                    SessionWorkRow(rowId = "n1", title = "brand_new_kind", status = "waiting_on_moon"),
                ),
            ),
        )
        compose.onNodeWithText("작업 2건 · 실패 1건").assertIsDisplayed()
        compose.onNodeWithText("끝났어요").assertIsDisplayed()
        compose.onNodeWithText("명령 실행 · 실패").assertDoesNotExist()
        compose.onNodeWithTag("session_work_toggle").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("brand_new_kind · waiting_on_moon").assertIsDisplayed()
        compose.onNodeWithText("긴 출력").assertDoesNotExist()
        compose.onNodeWithTag("session_work_row_c1").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("긴 출력").assertIsDisplayed()
    }

    @Test
    fun anAnswerWithoutWorkHasNoCard() {
        show(ProjectSessionMessage(messageId = "a1", role = BotChatRole.ASSISTANT, content = "안녕"))
        compose.onNodeWithText("안녕").assertIsDisplayed()
        compose.onNodeWithTag("session_work_card").assertDoesNotExist()
    }
}
