package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.screens.ArchiveStep
import com.agentflow.mobile.ui.screens.ArchiveTasksSheet
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ArchiveTasksSheetTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun aSheetThatCanNoLongerArchiveKeepsItsButtonsAndSaysWhy() {
        compose.setContent {
            AgentFlowTheme {
                ArchiveTasksSheet(
                    step = ArchiveStep.Ask("s-pm", emptyList()),
                    blockedReason = "연결이 끊겨 보관할 수 없어요.",
                    busy = false,
                    rereading = false,
                    error = null,
                    onChoose = { _, _ -> },
                    onReload = {},
                    onOpenArchive = {},
                    onClose = {},
                )
            }
        }

        compose.onNodeWithText("연결이 끊겨 보관할 수 없어요.").assertIsDisplayed()
        compose.onNodeWithTag("archive-tasks-keep").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithTag("archive-tasks-stop").performScrollTo().assertIsNotEnabled()
    }
}
