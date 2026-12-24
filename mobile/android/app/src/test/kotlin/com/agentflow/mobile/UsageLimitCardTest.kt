package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.screens.LimitNoticeDialog
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.UsageLimitUi
import com.agentflow.mobile.ui.screens.canStartWithAnotherAccount
import com.agentflow.mobile.ui.screens.usageLimitBody
import com.agentflow.mobile.ui.screens.usageLimitReset
import com.agentflow.mobile.ui.screens.usageLimitTitle
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.time.Instant
import java.time.ZoneId
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h1200dp-xhdpi")
class UsageLimitCardTest {
    @get:Rule
    val compose = createComposeRule()

    private val seoul = ZoneId.of("Asia/Seoul")
    private val now = Instant.parse("2026-12-23T03:00:00Z").toEpochMilli()
    private var opened = 0

    private fun at(iso: String) = Instant.parse(iso).toEpochMilli()

    private fun limit(resetsAt: Long? = null, resumes: Boolean? = null, canPick: Boolean = false) =
        UsageLimitUi(now, resetsAt, resumes, canPick) { opened += 1 }

    private fun failure(id: String, position: Int, code: String) = SessionItemDto(
        sessionId = "s-1",
        turnId = "t",
        position = position,
        item = Json.parseToJsonElement("""{"id":"$id","kind":"error","status":"failed","error":{"code":"$code","message":"Claude 사용 한도에 도달했습니다"}}"""),
    )

    private fun messages(vararg items: SessionItemDto): List<ProjectSessionMessage> =
        DeskMappers.mapSessionDetail(SessionDetailResponseDto(items = items.toList()), "s-1").messages

    private fun show(messages: List<ProjectSessionMessage>, status: String = "idle", provider: String = "claude") = compose.setContent {
        CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        session = ProjectSessionSummary(sessionId = "s-1", projectId = "p", title = "대화", status = status, provider = provider),
                        messages = messages.toImmutableList(),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    usageLimit = limit(),
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onInterrupt = {},
                    onRetry = {},
                    onBack = {},
                )
            }
        }
    }

    @Test
    fun theTextFollowsWhatTheServerWillDo() {
        val today = at("2026-12-23T05:30:00Z")
        assertEquals(
            "오늘 14:30에 다시 쓸 수 있어요. 컴퓨터에서 AgentFlow를 켜 두면 한도가 풀린 뒤 이 대화를 이어서 해요. 이어지지 않으면 직접 다시 보내 주세요.",
            usageLimitBody(limit(today, resumes = true), seoul),
        )
        assertEquals(
            "오늘 14:30에 다시 쓸 수 있어요. 그 뒤에 직접 다시 보내 주세요. 지금 설정을 켜도 이미 멈춘 대화는 이어지지 않아요.",
            usageLimitBody(limit(today, resumes = false), seoul),
        )
        assertEquals(
            "내일 00:10에 다시 쓸 수 있어요. 한도가 풀린 뒤에도 멈춰 있으면 직접 다시 보내 주세요.",
            usageLimitBody(limit(at("2026-12-23T15:10:00Z")), seoul),
        )
        assertEquals(
            "1월 2일 12:00에 다시 쓸 수 있어요. 그 뒤에 직접 다시 보내 주세요.",
            usageLimitBody(limit(at("2027-01-02T03:00:00Z"), resumes = true), seoul),
        )
        assertEquals(
            "다시 쓸 수 있는 시각을 확인하지 못했어요. 한도가 풀린 뒤에도 멈춰 있으면 직접 다시 보내 주세요.",
            usageLimitBody(limit(resumes = true), seoul),
        )
        assertEquals(
            "다시 쓸 수 있는 시각이 지났어요. 한도가 풀린 뒤에도 멈춰 있으면 직접 다시 보내 주세요.",
            usageLimitBody(limit(now, resumes = true), seoul),
        )
        assertEquals(
            "다시 쓸 수 있는 시각이 지났어요. 한도가 풀리면 직접 다시 보내 주세요. 지금 설정을 켜도 이미 멈춘 대화는 이어지지 않아요. " +
                "다른 계정으로 하려면 한도 설정의 연결 계정에서 고른 뒤, 프로젝트의 새 작업으로 새 대화를 시작하세요.",
            usageLimitBody(limit(now, resumes = false, canPick = true), seoul),
        )
    }

    private fun account(id: String, state: String = "verified") = ProviderAccountItem(
        id = id,
        provider = ProviderId("claude"),
        label = id,
        authMode = "subscription_cli",
        enabled = true,
        priority = 1,
        verificationState = state,
    )

    private fun accounts(vararg items: ProviderAccountItem, allowed: Boolean = true) = AccountFailoverUiState(
        slices = persistentListOf(
            ProviderFailoverSlice(ProviderId("claude"), availableAccounts = items.toList().toImmutableList()),
        ),
        allowConversationAccountSwitch = allowed,
    )

    @Test
    fun anotherAccountIsOfferedOnlyWhenTheNewConversationWouldUseIt() {
        val two = accounts(account("a"), account("b"))
        assertTrue(canStartWithAnotherAccount(two, "claude", project("claude")))
        assertTrue(canStartWithAnotherAccount(two, "claude", project(null)))
        assertFalse(canStartWithAnotherAccount(two, "claude", null))
        assertFalse(canStartWithAnotherAccount(two, "claude", project("codex")))
        assertFalse(canStartWithAnotherAccount(two, "codex", project("codex")))
        assertFalse(canStartWithAnotherAccount(two, null, project(null)))
        assertFalse(canStartWithAnotherAccount(accounts(account("a")), "claude", project("claude")))
        assertFalse(canStartWithAnotherAccount(accounts(account("a"), account("b", "needs_login")), "claude", project("claude")))
        assertFalse(canStartWithAnotherAccount(accounts(account("a"), account("b"), allowed = false), "claude", project("claude")))
        assertFalse(
            canStartWithAnotherAccount(
                two.copy(selectedNewChatAccounts = persistentMapOf(ProviderId("codex") to "c")),
                "claude",
                project(null),
            ),
        )
    }

    private fun project(defaultProvider: String?) = RegisteredProject("p", "Alpha", defaultProvider = defaultProvider)

    @Test
    fun everyRegisteredProviderIsNamedAndOffersItsOwnSecondAccount() {
        testProviders.entries.forEach { entry ->
            val provider = entry.id
            assertEquals("${entry.displayName} 사용 한도가 찼어요", usageLimitTitle(testProviders, provider.wire))
            val two = AccountFailoverUiState(
                slices = persistentListOf(
                    ProviderFailoverSlice(
                        provider,
                        availableAccounts = persistentListOf(
                            account("a").copy(provider = provider),
                            account("b").copy(provider = provider),
                        ),
                    ),
                ),
                allowConversationAccountSwitch = true,
            )
            assertTrue(provider.wire, canStartWithAnotherAccount(two, provider.wire, project(provider.wire), testProviders))
        }
    }

    @Test
    fun anUnknownProviderKeepsItsNameAndIsOfferedNoAccount() {
        show(messages(failure("e-1", 1, "usage_limit_reached")), provider = "local-llm")
        compose.onNodeWithText("local-llm 사용 한도가 찼어요").assertIsDisplayed()
        assertFalse(canStartWithAnotherAccount(accounts(account("a"), account("b")), "local-llm", project(null)))
        assertFalse(canStartWithAnotherAccount(accounts(account("a"), account("b")), "local-llm", project("local-llm")))
    }

    @Test
    fun aResetTimeThatIsNotATimestampIsShownAsSent() {
        listOf("Monday 00:00 UTC", "3am").forEach { sent ->
            assertEquals("다시 쓸 수 있는 시각: $sent.", usageLimitReset(now, null, sent, seoul))
        }
    }

    @Test
    fun theServersOwnErrorTextCanBeOpenedOnTheCard() {
        show(messages(failure("e-1", 1, "usage_limit_reached")))
        compose.onAllNodesWithText("Claude 사용 한도에 도달했습니다").assertCountEquals(0)
        compose.onNodeWithText("서버 오류 글").performClick()
        compose.onNodeWithText("Claude 사용 한도에 도달했습니다").assertIsDisplayed()
    }

    @Test
    fun aConversationStoppedByTheLimitOffersOnlyTheSettings() {
        show(messages(failure("e-1", 1, "usage_limit_reached")))
        compose.onNodeWithText("Claude 사용 한도가 찼어요").assertIsDisplayed()
        compose.onNodeWithTag("usage-limit-settings").assertIsDisplayed().performClick()
        assertEquals(1, opened)
        compose.onAllNodes(hasText("기다리기", substring = true) and hasClickAction()).assertCountEquals(0)
    }

    @Test
    fun onlyTheLatestLimitStopGetsTheCard() {
        show(messages(failure("e-1", 1, "usage_limit_reached"), failure("e-2", 2, "usage_limit_reached")))
        compose.onAllNodesWithTag("usage-limit-card").assertCountEquals(1)
    }

    @Test
    fun anotherFailureShowsNoCard() {
        show(messages(failure("e-1", 1, "auth_required")))
        compose.onAllNodesWithTag("usage-limit-card").assertCountEquals(0)
    }

    @Test
    fun aTurnThatIsRunningAgainShowsNoCard() {
        show(messages(failure("e-1", 1, "usage_limit_reached")), status = "running")
        compose.onAllNodesWithTag("usage-limit-card").assertCountEquals(0)
    }

    @Test
    fun theNoticeForAnotherConversationNamesTheTimeAndOpensTheSettings() {
        val notice = DeskRealtimeEvent.ProviderLimitReached(
            sessionId = "s-2",
            projectId = "p",
            provider = "codex",
            model = null,
            accountId = null,
            accountLabel = null,
            resetsAt = "2027-01-02T12:00:00+09:00",
            allBackupsLimited = false,
            recommendedBackupAccountId = null,
            recommendedBackupAccountLabel = null,
            message = "",
            lastPrompt = null,
            timestampEpochMs = now,
        )
        assertEquals(at("2027-01-02T03:00:00Z"), notice.resetsAtEpochMs)
        assertEquals(null, notice.copy(resetsAt = "16:20").resetsAtEpochMs)
        compose.setContent { CompositionLocalProvider(LocalProviderDirectory provides testProviders) { AgentFlowTheme { LimitNoticeDialog(notice, now, hasCard = true, { opened += 1 }, {}) } } }
        compose.onNodeWithText("Codex 사용 한도가 찼어요").assertIsDisplayed()
        compose.onNodeWithText("에 다시 쓸 수 있어요.", substring = true).assertIsDisplayed()
        compose.onAllNodesWithTag("limit-modal-do-not-ask").assertCountEquals(0)
        compose.onAllNodesWithText("자동 전환 켜기").assertCountEquals(0)
        compose.onAllNodesWithText("다음에 묻지 않기", substring = true).assertCountEquals(0)
        compose.onNodeWithText("한도 설정").performClick()
        assertEquals(1, opened)
    }
}
