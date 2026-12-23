package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.domain.repository.NewChatAccount
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.AccountFields
import com.agentflow.mobile.ui.screens.ProviderCliUpdatesReadOnlySection
import com.agentflow.mobile.viewmodel.newChatAccount
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1600dp-xhdpi")
class AnyProviderScreensTest {
    @get:Rule
    val composeRule = createComposeRule()

    private fun show(providers: ProviderDirectory = testProviders, content: @Composable () -> Unit) {
        composeRule.setContent {
            AgentFlowTheme { CompositionLocalProvider(LocalProviderDirectory provides providers, content = content) }
        }
    }

    @Test
    fun accountListShowsNewProvidersAndSaysWhyOneHasNoAccounts() {
        val account = ProviderAccountItem(
            "a1", ProviderId("aurora"), "계정 1", "subscription_cli", true, 0,
            verificationState = "verified", providerName = "오로라",
        )
        val state = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(
                AccountFailoverSnapshot(accounts = persistentListOf(account), providers = testProviders),
            ),
        )
        val picked = mutableListOf<String>()
        show {
            AccountFailoverSectionPanel(
                stateProvider = { state },
                onRetryLoad = {},
                canSwitchConversationAccount = true,
                onSelectConversationAccount = { picked += "${it.provider.wire}:${it.id}" },
            )
        }
        composeRule.onNodeWithText("오로라 (1)").assertIsDisplayed()
        composeRule.onNodeWithText("정보 미제공").assertIsDisplayed()
        composeRule.onNodeWithText("노바 로컬 (0)").assertIsDisplayed()
        composeRule.onNodeWithText("이 프로바이더는 로그인 계정을 쓰지 않습니다.").assertIsDisplayed()
        composeRule.onNodeWithTag("connected-account-detail-aurora-a1").performClick()
        composeRule.onNodeWithText("이번 새 대화에 선택").performClick()
        assertEquals(listOf("aurora:a1"), picked)
    }

    @Test
    fun addAccountPicksTheServerIdAndBlocksProvidersWithoutLogin() {
        val picked = mutableListOf<String>()
        var name by mutableStateOf("")
        show {
            Column { AccountFields(testProviders.entries, null, name, busy = false, onProvider = { picked += it }, onName = { name = it }) }
        }
        composeRule.onNode(hasText("노바 로컬")).assertHasNoClickAction()
        composeRule.onNodeWithText("이 프로바이더는 로그인 계정을 쓰지 않습니다.").assertIsDisplayed()
        composeRule.onNode(hasText("오로라")).assertHasClickAction().performClick()
        composeRule.onNode(hasSetTextAction()).performTextInput("새 계정")
        composeRule.waitForIdle()
        assertEquals(listOf("aurora"), picked)
        assertEquals("새 계정", name)
    }

    @Test
    fun addAccountSaysWhenTheListIsMissing() {
        show { Column { AccountFields(emptyList(), null, "", busy = false, onProvider = {}, onName = {}) } }
        composeRule.onNodeWithText("프로바이더 목록을 받지 못했습니다", substring = true).assertIsDisplayed()
    }

    @Test
    fun newChatUsesTheAccountPickedForANewProvider() {
        val picked = mapOf(ProviderId("aurora") to "a1", ProviderId("claude") to "c1")
        assertEquals(NewChatAccount("aurora-cli", "a1"), newChatAccount(testProviders, "aurora-cli", picked))
        assertEquals(NewChatAccount("claude-code", "c1"), newChatAccount(testProviders, "claude-code", picked))
        assertNull(newChatAccount(testProviders, "nova-local", picked))
        assertNull(newChatAccount(testProviders, null, picked))
        assertEquals(NewChatAccount("aurora", "a1"), newChatAccount(testProviders, null, mapOf(ProviderId("aurora") to "a1")))
    }

    @Test
    fun cliListShowsNewProvidersBeforeTheirStateArrives() {
        show {
            ProviderCliUpdatesReadOnlySection(
                host = null,
                updatesState = UpdatesUiState(overview = HostUpdatesOverview(providers = testProviders)),
                onRefreshUpdates = {},
            )
        }
        composeRule.onNodeWithTag("update-cli-card-aurora").assertIsDisplayed()
        composeRule.onNodeWithText("오로라 CLI", substring = true).assertExists()
        composeRule.onNodeWithTag("update-cli-card-nova-local").assertExists()
    }
}
