package com.agentflow.mobile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.HostUpdatesOverview
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.UpdatesUiState
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.AccountDialog
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.ProjectEditor
import com.agentflow.mobile.ui.screens.ProjectForm
import com.agentflow.mobile.ui.screens.ProviderCliUpdatesReadOnlySection
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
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
    fun addAccountSendsTheServerIdAndBlocksProvidersWithoutLogin() {
        val saved = mutableListOf<WorkspaceEdit.Account>()
        show { AccountDialog(close = {}, save = { saved += it; Result.success("a2") }) }
        composeRule.onNode(hasText("노바 로컬")).assertHasNoClickAction()
        composeRule.onNode(hasText("오로라")).assertHasClickAction().performClick()
        composeRule.onNode(hasSetTextAction()).performTextInput("새 계정")
        composeRule.onNodeWithText("저장").performClick()
        composeRule.waitForIdle()
        assertEquals(listOf(WorkspaceEdit.Account(ProviderId("aurora"), "새 계정")), saved)
    }

    @Test
    fun addAccountSaysWhenTheListIsMissing() {
        show(ProviderDirectory()) { AccountDialog(close = {}, save = { Result.success("") }) }
        composeRule.onNodeWithText("프로바이더 목록을 받지 못했습니다", substring = true).assertIsDisplayed()
    }

    @Test
    fun newChatUsesTheAccountPickedForANewProvider() {
        val sent = mutableListOf<WorkspaceEdit>()
        show {
            ProjectEditor(
                form = ProjectForm.START,
                project = RegisteredProject("p1", "Alpha", defaultProvider = "aurora-cli"),
                session = null,
                writable = true,
                busy = false,
                error = null,
                onModels = { Result.success(emptyList()) },
                loadVision = { Result.success("") },
                onClose = {},
                submit = { sent += it },
                selectedNewChatAccounts = mapOf(ProviderId("aurora") to "a1", ProviderId("claude") to "c1"),
            )
        }
        composeRule.onNode(hasSetTextAction()).performTextInput("첫 대화")
        composeRule.onNodeWithText("대화 열기").performClick()
        val start = sent.single() as WorkspaceEdit.Start
        assertEquals("aurora-cli" to "a1", start.provider to start.accountId)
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
        composeRule.onNodeWithTag("update-cli-card-aurora").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("오로라 CLI", substring = true).assertExists()
        composeRule.onNodeWithTag("update-cli-card-nova-local").assertExists()
    }
}
