package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.LimitNoticeDialog
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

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

    @Test
    fun unknownFutureProviderDisplaysNAccountsAndEnforcesMobileLoginBoundary() {
        val futureId = ProviderId("future-provider-x")
        val futureDirectory = ProviderDirectory(
            persistentListOf(
                ProviderEntry(
                    id = futureId,
                    displayName = "퓨처 프로바이더",
                    usesLogin = true,
                    accountCapabilities = ProviderAccountCapabilities(
                        officialLogin = true,
                        identityVerification = true,
                        isolatedMultiProfile = true,
                        individualLogout = false,
                        concurrentMultiAccount = true,
                    ),
                ),
            ),
        )
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem("fx1", futureId, "계정 1", "subscription_cli", true, 0, remainingPercent = 80, defaultDisplayNumber = 1, verificationState = "verified", isolationStatus = "isolated_verified", providerName = "퓨처 프로바이더"),
                ProviderAccountItem("fx2", futureId, "계정 2", "subscription_cli", true, 1, remainingPercent = 40, defaultDisplayNumber = 2, verificationState = "verified", isolationStatus = "isolated_verified", providerName = "퓨처 프로바이더"),
                ProviderAccountItem("fx3", futureId, "계정 3", "subscription_cli", true, 2, remainingPercent = 10, defaultDisplayNumber = 3, verificationState = "needs_login", isolationStatus = "isolated_verified", providerName = "퓨처 프로바이더"),
            ),
            allowConversationAccountSwitch = true,
            providers = futureDirectory,
        )
        val uiState = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(snapshot),
            allowConversationAccountSwitch = true,
        )
        val selected = mutableListOf<String>()

        composeRule.setContent {
            AgentFlowTheme {
                AccountFailoverSectionPanel(
                    stateProvider = { uiState },
                    onRetryLoad = {},
                    hostName = "Studio Mac",
                    canSwitchConversationAccount = true,
                    onSelectConversationAccount = { selected += it.id },
                    canStartCliLogin = false,
                )
            }
        }

        composeRule.onNodeWithTag("mobile-login-boundary-notice").assertIsDisplayed()
        composeRule.onNodeWithText(ProviderLoginContract.MOBILE_LOGIN_NOTICE_TITLE).assertIsDisplayed()
        composeRule.onNodeWithText("퓨처 프로바이더 (3)").assertIsDisplayed()
        composeRule.onNodeWithText("다중 계정 지원 (3) · 호스트에서 로그인·등록").assertIsDisplayed()
        composeRule.onAllNodesWithText("authUrl", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("userCode", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("ABCD-1234", substring = true).assertCountEquals(0)
        composeRule.onNodeWithTag("connected-account-detail-future-provider-x-fx3").performClick()
        composeRule.onAllNodesWithText("이번 새 대화에 선택").assertCountEquals(0)
        composeRule.onNodeWithText("닫기").performClick()
        composeRule.onNodeWithTag("connected-account-detail-future-provider-x-fx2").performClick()
        composeRule.onNodeWithText("이번 새 대화에 선택").assertIsDisplayed().performClick()
        assertEquals(listOf("fx2"), selected)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w320dp-h960dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun captureMultiAccountMobileBoundaryAt320dpLightAndDark() {
        val futureId = ProviderId("provider-next")
        val directory = ProviderDirectory(
            persistentListOf(
                ProviderEntry(
                    id = futureId,
                    displayName = "Next Provider",
                    usesLogin = true,
                    accountCapabilities = ProviderAccountCapabilities(
                        officialLogin = true,
                        identityVerification = true,
                        isolatedMultiProfile = true,
                        concurrentMultiAccount = true,
                    ),
                ),
            ),
        )
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = persistentListOf(
                ProviderAccountItem("p1", futureId, "계정 1", "subscription_cli", true, 0, remainingPercent = 82, defaultDisplayNumber = 1, verificationState = "verified", isolationStatus = "isolated_verified", providerName = "Next Provider"),
                ProviderAccountItem("p2", futureId, "계정 2", "subscription_cli", true, 1, remainingPercent = 35, defaultDisplayNumber = 2, verificationState = "verified", isolationStatus = "isolated_verified", providerName = "Next Provider"),
                ProviderAccountItem("p3", futureId, "계정 3", "subscription_cli", true, 2, remainingPercent = 0, isLimited = true, defaultDisplayNumber = 3, verificationState = "needs_login", isolationStatus = "isolated_verified", providerName = "Next Provider"),
            ),
            allowConversationAccountSwitch = true,
            providers = directory,
        )
        val uiState = AccountFailoverUiState(
            slices = AccountFailoverProjection.buildSlices(snapshot),
            allowConversationAccountSwitch = true,
            selectedNewChatAccounts = persistentMapOf(futureId to "p1"),
        )
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null
        val outDir = File("build/reports/screenshots/d20-accounts")

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                hostView = LocalView.current
                Box(
                    modifier = Modifier
                        .background(AgentFlowTokens.colors.bg)
                        .padding(AgentFlowSpacing.s3u),
                ) {
                    AccountFailoverSectionPanel(
                        stateProvider = { uiState },
                        onRetryLoad = {},
                        hostName = "Studio Mac",
                        canSwitchConversationAccount = true,
                        onSelectConversationAccount = {},
                        canStartCliLogin = false,
                    )
                }
            }
        }
        savePng(renderView { hostView }, File(outDir, "accounts-d20-light-320.png"))
        composeRule.runOnIdle { darkTheme = true }
        composeRule.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "accounts-d20-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        composeRule.waitForIdle()
        return composeRule.runOnIdle {
            val v = requireNotNull(provider())
            val width = v.width.takeIf { it > 0 } ?: v.measuredWidth
            val height = v.height.takeIf { it > 0 } ?: v.measuredHeight
            assertTrue(width > 0 && height > 0)
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            v.draw(Canvas(bitmap))
            bitmap
        }
    }

    private fun savePng(bitmap: Bitmap, outFile: File) {
        outFile.parentFile?.mkdirs()
        FileOutputStream(outFile).use { stream ->
            assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
        }
        assertTrue(outFile.exists() && outFile.length() > 0L)
        bitmap.recycle()
    }
}
