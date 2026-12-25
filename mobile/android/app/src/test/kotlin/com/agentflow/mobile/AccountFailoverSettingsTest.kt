package com.agentflow.mobile

import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.LimitNoticeDialog
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class AccountFailoverSettingsTest {

    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun accountRecoveryClassifierDistinguishesExpiredTransientAndMismatch() {
        val expired = ProviderAccountItem(
            id = "cl2",
            provider = ProviderId("claude"),
            label = "계정 2",
            authMode = "subscription_cli",
            enabled = true,
            priority = 1,
            displayAlias = "노을",
            defaultDisplayNumber = 2,
            verificationState = "needs_login",
            failureClass = "cli_auth_expired",
            providerName = "Claude",
        )
        assertEquals("노을", expired.displayLabel)
        assertEquals("Claude · 노을에 다시 로그인하세요", AccountRecoveryClassifier.classify(expired)?.title)

        val fallbackNum = expired.copy(id = "cl3", label = "legacy-raw-id", displayAlias = null, defaultDisplayNumber = 3, verificationState = null)
        assertEquals("계정 3", fallbackNum.displayLabel)
        assertFalse(fallbackNum.isVerified)

        val transient = expired.copy(id = "cl1", displayAlias = null, failureClass = "auth_check_delayed", verificationState = "verified")
        assertTrue(transient.isVerified)
        assertEquals("연결을 다시 확인하고 있어요", AccountRecoveryClassifier.classify(transient)?.title)

        val mismatch = expired.copy(id = "cx1", provider = ProviderId("codex"), failureClass = "account_org_mismatch")
        assertEquals("이 대화와 연결된 계정이 달라요", AccountRecoveryClassifier.classify(mismatch)?.title)
    }

    @Test
    fun connectedAccountsPanelRendersAliasesWithoutAutoSwitchOrHostRegistration() {
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem(
                    id = "cx1",
                    provider = ProviderId("codex"),
                    label = "계정 1",
                    authMode = "subscription_cli",
                    enabled = true,
                    priority = 0,
                    remainingPercent = 65,
                    quotaWindows = persistentListOf(
                        AccountQuotaWindowSummary("5h", "5시간 한도", 65, false, "16:20"),
                        AccountQuotaWindowSummary("weekly", "주간 한도", 88, false, "일 00:00"),
                    ),
                    usageCheckedAt = "2026-12-20T05:10:00Z",
                    defaultDisplayNumber = 1,
                    verificationState = "verified",
                    lastCheckedAt = "2026-12-20T05:00:00Z",
                ),
                ProviderAccountItem("cx2", ProviderId("codex"), "계정 2", "subscription_cli", true, 1, remainingPercent = 0, isLimited = true, defaultDisplayNumber = 2, displayAlias = "새벽", verificationState = "verified"),
                ProviderAccountItem("cx3", ProviderId("codex"), "계정 3", "api_key", true, 2, remainingPercent = null, defaultDisplayNumber = 3, verificationState = "verified"),
            ),
            allowConversationAccountSwitch = false,
            providers = testProviders,
        )
        val uiState = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(snapshot),
            allowConversationAccountSwitch = false,
        )

        composeRule.setContent {
            AgentFlowTheme {
                AccountFailoverSectionPanel(
                    stateProvider = { uiState },
                    onRetryLoad = {},
                    hostName = "Studio Mac",
                    canSwitchConversationAccount = false,
                )
            }
        }

        composeRule.onNodeWithTag("mobile-connected-accounts-panel").assertIsDisplayed()
        composeRule.onNodeWithText("계정 1").assertIsDisplayed()
        composeRule.onNodeWithText("5시간 한도 잔여 65% · 주간 한도 잔여 88%").assertIsDisplayed()
        composeRule.onNodeWithText("새벽").assertIsDisplayed()
        composeRule.onNodeWithText("계정 3").assertIsDisplayed()
        composeRule.onNodeWithText("API 키 과금 · 구독 한도와 별도").assertIsDisplayed()
        composeRule.onNodeWithText("한도 도달 (0%)").assertIsDisplayed()
        composeRule.onAllNodesWithText("자동 전환", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("다음에 묻지 않기", substring = true).assertCountEquals(0)
    }

    @Test
    fun limitNoticeDialogOmitsDoNotAskAgainAndAutoSwitchControls() {
        val notice = DeskRealtimeEvent.ProviderLimitReached(
            sessionId = "s1",
            projectId = "p1",
            provider = "codex",
            model = "gpt-5",
            accountId = "cx1",
            accountLabel = "계정 1",
            resetsAt = "16:20",
            allBackupsLimited = false,
            recommendedBackupAccountId = "cx2",
            recommendedBackupAccountLabel = "계정 2",
            message = "한도 도달",
            lastPrompt = null,
            timestampEpochMs = 1234L,
        )

        composeRule.setContent {
            AgentFlowTheme {
                LimitNoticeDialog(
                    notice = notice,
                    providers = testProviders,
                    onOpenSettings = {},
                    onDismiss = {},
                )
            }
        }

        composeRule.onNodeWithText("Codex 구독 한도에 도달했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("16:20", substring = true).assertIsDisplayed()
        composeRule.onAllNodesWithTag("limit-modal-do-not-ask").assertCountEquals(0)
        composeRule.onAllNodesWithText("자동 전환 켜기").assertCountEquals(0)
    }

    @Test
    fun mobileStandardSwitchPermissionHonorsHostFlagAndVerifiedState() {
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem("cx1", ProviderId("codex"), "계정 1", "subscription_cli", true, 0, remainingPercent = 65, defaultDisplayNumber = 1, verificationState = "verified"),
                ProviderAccountItem("cx2", ProviderId("codex"), "계정 2", "subscription_cli", true, 1, remainingPercent = null, defaultDisplayNumber = 2, verificationState = "unverified"),
            ),
            allowConversationAccountSwitch = true,
            providers = testProviders,
        )
        val uiState = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(snapshot),
            allowConversationAccountSwitch = true,
        )
        val selectedIds = mutableListOf<String>()

        composeRule.setContent {
            AgentFlowTheme {
                AccountFailoverSectionPanel(
                    stateProvider = { uiState },
                    onRetryLoad = {},
                    hostName = "Studio Mac",
                    canSwitchConversationAccount = true,
                    onSelectConversationAccount = { selectedIds += it.id },
                )
            }
        }

        composeRule.onNodeWithText("Studio Mac · 새 대화 계정 선택 허용됨").assertIsDisplayed()
        composeRule.onNodeWithTag("connected-account-detail-codex-cx1").performClick()
        composeRule.onNodeWithText("이번 새 대화에 선택").assertIsDisplayed().performClick()
        assertEquals(listOf("cx1"), selectedIds)
    }

    @Test
    fun mobileReadonlyDeviceBlocksSwitchingEvenWhenHostAllowsSwitch() {
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem("cx1", ProviderId("codex"), "계정 1", "subscription_cli", true, 0, remainingPercent = 65, defaultDisplayNumber = 1, verificationState = "verified"),
            ),
            allowConversationAccountSwitch = true,
            providers = testProviders,
        )
        val uiState = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(snapshot),
            allowConversationAccountSwitch = true,
        )

        composeRule.setContent {
            AgentFlowTheme {
                AccountFailoverSectionPanel(
                    stateProvider = { uiState },
                    onRetryLoad = {},
                    hostName = "Studio Mac",
                    canSwitchConversationAccount = false,
                    onSelectConversationAccount = null,
                )
            }
        }

        composeRule.onNodeWithText("Studio Mac · 조회 전용").assertIsDisplayed()
        composeRule.onNodeWithTag("connected-account-detail-codex-cx1").performClick()
        composeRule.onAllNodesWithText("이번 새 대화에 선택").assertCountEquals(0)
    }
}
