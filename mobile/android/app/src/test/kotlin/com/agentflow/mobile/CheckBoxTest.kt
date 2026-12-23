package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertWidthIsEqualTo
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import com.agentflow.mobile.core.designsystem.components.DsCheckbox
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChecklistItem
import com.agentflow.mobile.core.model.BotChecklistSnapshot
import com.agentflow.mobile.ui.screens.BotChecklistCard
import com.agentflow.mobile.viewmodel.BotParityUiState
import kotlinx.collections.immutable.persistentSetOf
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h1000dp-xhdpi")
class CheckBoxTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun theBoxIsTheSameSizeOnAndOff() {
        compose.setContent {
            AgentFlowTheme {
                Column {
                    DsCheckbox(checked = true, Modifier.testTag("on"))
                    DsCheckbox(checked = false, Modifier.testTag("off"))
                }
            }
        }
        listOf("on", "off").forEach { compose.onNodeWithTag(it).assertWidthIsEqualTo(20.dp).assertHeightIsEqualTo(20.dp) }
    }

    @Test
    fun theWholeChecklistRowIsTheTouchTarget() {
        val sent = mutableListOf<Triple<String, Boolean, String?>>()
        val items = listOf("a", "b", "c").map { BotChecklistItem(itemId = "item-$it", checked = it == "b", updatedAt = "") }
        val state = BotParityUiState(
            writable = true,
            checklist = BotChecklistSnapshot("bot", "block", "talk", items, isRunDoneTruth = false, createsApproval = false),
            busyChecklistItemIds = persistentSetOf("item-c"),
        )
        compose.setContent {
            AgentFlowTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    BotChecklistCard(state, onSelectBlock = {}, onToggleItem = { id, checked, talk -> sent += Triple(id, checked, talk) })
                }
            }
        }
        fun row(id: String) = compose.onNode(isToggleable() and hasText(id)).performScrollTo()
        row("item-a").assertIsOff().assertHeightIsAtLeast(48.dp).performClick()
        row("item-b").assertIsOn().performClick()
        row("item-c").assertIsNotEnabled()
        assertEquals(listOf(Triple("item-a", true, "talk"), Triple("item-b", false, "talk")), sent)
    }
}
