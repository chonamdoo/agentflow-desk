package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.WaitingKind
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.NeedsYouDescriptorDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeReducer
import com.agentflow.mobile.domain.mvi.HomeUiIntent
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.resolveApprovalDetailReadState
import com.agentflow.mobile.ui.screens.titleKo
import com.agentflow.mobile.ui.screens.visiblePendingConfirmCount
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ApprovalEmptyErrorParityTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun host() = HostProfile(
        id = "host-811",
        displayName = "Studio Mac",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private fun emptySnapshot() = DeskSnapshot(
        serverVersion = "0.8.0",
        generatedAt = "2026-12-14T00:00:00Z",
        estop = EstopState(active = false),
        bots = emptyList(),
        approvals = emptyList(),
        rooms = emptyList(),
        boardCards = emptyList(),
        notifications = emptyList(),
        evidence = emptyList(),
        orchestratorSessionId = null,
        approvalFeedState = ApprovalFeedState.Loaded(emptyList()),
    )

    private val networkFailure = HomeUiIntent.LoadFailed("Failed to connect to /127.0.0.1:19122")

    private fun HomeUiState.after(vararg intents: HomeUiIntent) =
        intents.fold(this) { state, intent -> HomeReducer.reduce(state, intent).state }

    @Test
    fun boardScreenRendersAuthoritativeEmptyWithoutFixedTopStopAndKeepsWarmErrorRetryDistinct() {
        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = { retried += 1 },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("확인").assertIsDisplayed()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertIsDisplayed()
        composeRule.onAllNodesWithText("정지").assertCountEquals(0)
        assertEquals(0, retried)
    }

    @Test
    fun boardScreenShowsWarmNetworkErrorWithRetryAndNeverCollapsesToEmpty() {
        val task = BoardCard("cached-run", "저장된 작업", "", CardState.BLOCKED, WaitingKind.CI, runId = "run")
        val home = mutableStateOf(
            HomeUiState(activeHost = host(), snapshot = emptySnapshot().copy(boardCards = listOf(task)))
                .after(networkFailure),
        )
        var opened: BoardCard? = null
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = home.value,
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = { opened = it },
                        onRetry = { home.value = home.value.after(HomeUiIntent.Reconnect, HomeUiIntent.Refresh) },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("Studio Mac에 다시 연결하는 중").assertIsDisplayed()
        composeRule.onNodeWithText("다시 연결").assertDoesNotExist()
        composeRule.onNodeWithText("저장된 작업").assertIsDisplayed()
        home.value = home.value.after(HomeUiIntent.Refresh, networkFailure)
        composeRule.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        composeRule.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        composeRule.onNodeWithText("까지 받음", substring = true).assertIsDisplayed()
        composeRule.onNodeWithText("최신 상태를 받지 못했습니다").assertDoesNotExist()
        composeRule.onNodeWithText("다시 시도").assertDoesNotExist()
        composeRule.onNodeWithText("다시 연결").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("Studio Mac에 다시 연결하는 중").assertIsDisplayed()
        composeRule.onNodeWithText("다시 연결").assertDoesNotExist()
        composeRule.onNodeWithText("확인 목록을 불러오는 중입니다.").assertDoesNotExist()
        composeRule.onNodeWithText("저장된 작업").performScrollTo().performClick()
        assertEquals(task, opened)
        composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
    }

    @Test
    fun boardScreenHidesStoredApprovalCardsUntilApprovalFeedIsAuthoritativeAgain() {
        val task = BoardCard("cached-run", "저장된 작업", "", CardState.BLOCKED, WaitingKind.CI, runId = "run")
        val item = DeskMappers.mapApproval(approvalDto(), null)
        val approval = BoardCard(
            "cached-approval",
            "저장된 승인 요청",
            "",
            CardState.NEEDS_YOU,
            WaitingKind.HUMAN,
            approvalId = item.approvalId,
        )
        val confirmed = emptySnapshot().copy(
            approvals = listOf(item),
            approvalFeedState = ApprovalFeedState.Loaded(listOf(item)),
            boardCards = listOf(approval, task),
        )
        val home = mutableStateOf(
            HomeUiState(activeHost = host(), snapshot = confirmed)
                .after(networkFailure, HomeUiIntent.Refresh, networkFailure),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = home.value,
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = {
                            val state = home.value
                            home.value = if (state.isHostOffline) {
                                state.after(HomeUiIntent.Reconnect, HomeUiIntent.Refresh)
                            } else {
                                state.after(HomeUiIntent.Refresh)
                            }
                        },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onAllNodesWithText("저장된 승인 요청").assertCountEquals(0)
        composeRule.onNodeWithText("저장된 작업").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("다시 연결").performClick()
        composeRule.onNodeWithText("Studio Mac에 다시 연결하는 중").assertIsDisplayed()
        composeRule.onAllNodesWithText(ApprovalReadFailureKind.OFFLINE.titleKo()).assertCountEquals(0)
        composeRule.onAllNodesWithText("저장된 승인 요청").assertCountEquals(0)
        composeRule.onNodeWithText("승인 요청은 최신 상태를 받은 뒤 다시 표시합니다.").performScrollTo().assertIsDisplayed()
        val forbidden = ApprovalFeedState.Error(ApprovalReadFailureKind.FORBIDDEN, "권한이 없습니다", 403)
        home.value = home.value.after(HomeUiIntent.SnapshotLoaded(confirmed.copy(approvalFeedState = forbidden)))
        composeRule.onNodeWithText("승인 요청 권한이 없습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 연결").assertDoesNotExist()
        composeRule.onNodeWithText("저장된 승인 요청").assertDoesNotExist()
        composeRule.onNodeWithText("다시 시도").performClick()
        composeRule.onNodeWithText("확인 목록을 불러오는 중입니다.").assertIsDisplayed()
        composeRule.onNodeWithText("저장된 승인 요청").assertDoesNotExist()
        home.value = home.value.after(HomeUiIntent.SnapshotLoaded(confirmed))
        composeRule.onNodeWithText("저장된 승인 요청").performScrollTo().assertIsDisplayed()
        assertEquals(2, home.value.visiblePendingConfirmCount())
        composeRule.onAllNodesWithText("승인 요청은 최신 상태를 받은 뒤 다시 표시합니다.").assertCountEquals(0)
        home.value = home.value.after(HomeUiIntent.SnapshotLoaded(emptySnapshot().copy(boardCards = confirmed.boardCards)))
        composeRule.onNodeWithText("저장된 승인 요청").assertDoesNotExist()
        assertEquals(1, home.value.visiblePendingConfirmCount())
        composeRule.onNodeWithText("승인 요청은 최신 상태를 받은 뒤 다시 표시합니다.").assertDoesNotExist()
        home.value = home.value.after(HomeUiIntent.SnapshotLoaded(emptySnapshot().copy(boardCards = listOf(task))))
        composeRule.onAllNodesWithText("저장된 승인 요청").assertCountEquals(0)
        composeRule.onNodeWithText("저장된 작업").performScrollTo().assertIsDisplayed()
    }

    private fun approvalDto() = BotApprovalDto(
        approvalId = "apr-811",
        botId = "bot-1",
        botName = "PR 리뷰",
        runId = "run-1",
        actionId = "docs.approve",
        actionClass = "write_external",
        descriptor = NeedsYouDescriptorDto(tool = "docs.approve", target = "README.md", actionClass = "write_external"),
        payloadSha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        policyEpoch = 1,
        reversible = true,
        tainted = false,
        status = "pending",
        botExplanation = "README.md 변경을 반영하기 전에 소유자 확인을 요청합니다.",
    )

    @Test
    fun mapperReadsBotExplanationFieldFromApprovalDto() {
        val dto = approvalDto()
        val mapped = DeskMappers.mapApproval(dto, null)
        assertEquals("README.md 변경을 반영하기 전에 소유자 확인을 요청합니다.", mapped.botProseNote)
        assertEquals(ActionClass.WRITE_EXTERNAL, mapped.descriptor.actionClass)

        val scopedDto = dto.copy(
            approvalId = "apr-811-scoped",
            actionId = "file.edit",
            actionClass = "write_scoped",
            descriptor = NeedsYouDescriptorDto(tool = "file.edit", target = "README.md", actionClass = "write_scoped"),
        )
        val scopedMapped = DeskMappers.mapApproval(scopedDto, null)
        assertEquals(ActionClass.WRITE_LOCAL, scopedMapped.descriptor.actionClass)
        assertEquals(ActionClass.WRITE_LOCAL, ActionClass.fromWire("write_scoped"))
    }

    @Test
    fun approvalDetailPreservesForbiddenReadStateWhenHomeSnapshotFailsWith403() {
        val forbidden = ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.FORBIDDEN,
            message = "스냅샷 조회 실패 (HTTP 403)",
            httpStatus = 403,
        )
        val homeState = HomeUiState(
            activeHost = host(),
            errorMessage = "스냅샷 조회 실패 (HTTP 403)",
        )
        val resolved = resolveApprovalDetailReadState(forbidden, homeState)
        assertEquals(forbidden, resolved)

        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = null,
                        inbox = InboxUiState(readState = forbidden),
                        nowMs = 1_765_000_000_000L,
                        dispatch = {},
                        onBack = {},
                        readStateOverride = resolved,
                        onRetry = { retried += 1 },
                    )
                }
            }
        }
        composeRule.onNodeWithText("승인 요청 권한이 없습니다").assertIsDisplayed()
        composeRule.onNodeWithText("스냅샷 조회 실패 (HTTP 403)").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 서버에 연결할 수 없습니다").assertCountEquals(0)
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, retried)
    }

    @Test
    fun approvalDetailPreservesMalformedResponseWithoutRawParserLeak() {
        val malformed = ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
            message = "스냅샷 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.",
        )
        val homeState = HomeUiState(
            activeHost = host(),
            errorMessage = "Unexpected JSON token at offset 0: Expected start of the object",
        )
        val resolved = resolveApprovalDetailReadState(malformed, homeState)
        assertEquals(malformed, resolved)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = null,
                        inbox = InboxUiState(readState = malformed),
                        nowMs = 1_765_000_000_000L,
                        dispatch = {},
                        onBack = {},
                        readStateOverride = resolved,
                        onRetry = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("승인 요청 형식을 해석하지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("스냅샷 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 서버에 연결할 수 없습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("Unexpected JSON", substring = true).assertCountEquals(0)
    }

    @Test
    fun approvalDetailShowsLoadingWhileRetryingAfterNetworkError() {
        val inboxError = ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.OFFLINE,
            message = "서버에 연결할 수 없어 승인 요청을 확인하지 못했습니다.",
        )
        val homeState = mutableStateOf(
            HomeReducer.reduce(
                HomeUiState(activeHost = host(), snapshot = emptySnapshot()),
                HomeUiIntent.LoadFailed("Failed to connect to /127.0.0.1:19122"),
            ).state,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = null,
                        inbox = InboxUiState(readState = inboxError),
                        nowMs = 1_765_000_000_000L,
                        dispatch = {},
                        onBack = {},
                        readStateOverride = resolveApprovalDetailReadState(inboxError, homeState.value),
                        onRetry = {
                            homeState.value = HomeReducer.reduce(homeState.value, HomeUiIntent.Refresh).state
                        },
                    )
                }
            }
        }
        composeRule.onNodeWithText("승인 서버에 연결할 수 없습니다").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 요청을 불러오는 중입니다.").assertCountEquals(0)
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("승인 요청을 불러오는 중입니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 서버에 연결할 수 없습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("다시 시도").assertCountEquals(0)
    }

    @Test
    fun approvalDetailShowsLoadingWhileRetryingAfterFeedServerError() {
        val feedError = ApprovalFeedState.Error(
            kind = ApprovalReadFailureKind.SERVER_ERROR,
            message = "서버 오류로 승인 요청을 불러오지 못했습니다 (HTTP 500).",
            httpStatus = 500,
        )
        val inboxError = ApprovalScreenReadState.Error(
            kind = feedError.kind,
            message = feedError.message,
            httpStatus = feedError.httpStatus,
        )
        val homeState = mutableStateOf(
            HomeReducer.reduce(
                HomeUiState(activeHost = host()),
                HomeUiIntent.SnapshotLoaded(emptySnapshot().copy(approvalFeedState = feedError)),
            ).state,
        )
        assertEquals(false, homeState.value.connectionLost)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = null,
                        inbox = InboxUiState(readState = inboxError),
                        nowMs = 1_765_000_000_000L,
                        dispatch = {},
                        onBack = {},
                        readStateOverride = resolveApprovalDetailReadState(inboxError, homeState.value),
                        onRetry = {
                            homeState.value = HomeReducer.reduce(homeState.value, HomeUiIntent.Refresh).state
                        },
                    )
                }
            }
        }
        composeRule.onNodeWithText("승인 요청을 불러오지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("승인 요청을 불러오는 중입니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 요청을 불러오지 못했습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("다시 시도").assertCountEquals(0)
    }

    @Test
    fun boardScreenShowsLoadingWhileRetryingAfterForbiddenFeedError() {
        val feedError = ApprovalFeedState.Error(
            kind = ApprovalReadFailureKind.FORBIDDEN,
            message = "승인 요청을 볼 권한이 없습니다.",
            httpStatus = 403,
        )
        val homeState = mutableStateOf(
            HomeReducer.reduce(
                HomeUiState(activeHost = host()),
                HomeUiIntent.SnapshotLoaded(emptySnapshot().copy(approvalFeedState = feedError)),
            ).state,
        )
        assertEquals(false, homeState.value.connectionLost)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = homeState.value,
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = {
                            homeState.value = HomeReducer.reduce(homeState.value, HomeUiIntent.Refresh).state
                        },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("승인 요청 권한이 없습니다").assertIsDisplayed()
        composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("확인 목록을 불러오는 중입니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인 요청 권한이 없습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("다시 시도").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
    }

    @Test
    fun boardScreenRetryAfterServerErrorTransitionsDirectlyToAuthoritativeEmpty() {
        val feedError = ApprovalFeedState.Error(
            kind = ApprovalReadFailureKind.SERVER_ERROR,
            message = "서버 오류로 승인 요청을 불러오지 못했습니다 (HTTP 500).",
            httpStatus = 500,
        )
        val homeState = mutableStateOf(
            HomeReducer.reduce(
                HomeUiState(activeHost = host()),
                HomeUiIntent.SnapshotLoaded(emptySnapshot().copy(approvalFeedState = feedError)),
            ).state,
        )
        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = homeState.value,
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = {
                            retried += 1
                            homeState.value = HomeReducer.reduce(homeState.value, HomeUiIntent.Refresh).state
                        },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText(ApprovalReadFailureKind.SERVER_ERROR.titleKo()).assertIsDisplayed()
        composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, retried)
        homeState.value = HomeReducer.reduce(homeState.value, HomeUiIntent.SnapshotLoaded(emptySnapshot())).state
        composeRule.onNodeWithText("확인").assertIsDisplayed()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertIsDisplayed()
        composeRule.onAllNodesWithText(ApprovalReadFailureKind.SERVER_ERROR.titleKo()).assertCountEquals(0)
        composeRule.onAllNodesWithText("확인 목록을 불러오는 중입니다.").assertCountEquals(0)
        composeRule.onAllNodesWithText("다시 시도").assertCountEquals(0)
        composeRule.onAllNodesWithText("정지").assertCountEquals(0)
    }

    @Test
    fun boardScreenRetryAfterOfflineTransitionsDirectlyToAuthoritativeEmpty() {
        val homeState = mutableStateOf(
            HomeUiState(activeHost = host(), snapshot = emptySnapshot())
                .after(networkFailure, HomeUiIntent.Refresh, networkFailure),
        )
        var retried = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = homeState.value,
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_000_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = {
                            retried += 1
                            homeState.value = homeState.value.after(HomeUiIntent.Reconnect, HomeUiIntent.Refresh)
                        },
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        assertEquals(0, retried)
        composeRule.onNodeWithText("다시 연결").assertIsDisplayed().performClick()
        composeRule.onNodeWithText("Studio Mac에 다시 연결하는 중").assertIsDisplayed()
        composeRule.onNodeWithText("다시 연결").assertDoesNotExist()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertDoesNotExist()
        assertEquals(1, retried)
        homeState.value = HomeReducer.reduce(homeState.value, HomeUiIntent.SnapshotLoaded(emptySnapshot())).state
        composeRule.onNodeWithText("확인").assertIsDisplayed()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertIsDisplayed()
        composeRule.onAllNodesWithTag("host-connection-line").assertCountEquals(0)
        composeRule.onNodeWithText("다시 연결").assertDoesNotExist()
        composeRule.onAllNodesWithText("최신 상태를 받지 못했습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인 목록을 불러오는 중입니다.").assertCountEquals(0)
        composeRule.onAllNodesWithText("다시 시도").assertCountEquals(0)
        composeRule.onAllNodesWithText("Failed to connect", substring = true).assertCountEquals(0)
    }

    @Test
    fun approvalDetailTreatsSyntheticConnectionLostAsNonAuthoritative() {
        val homeState = HomeUiState(
            activeHost = host(),
            snapshot = emptySnapshot(),
            errorMessage = null,
            isLoading = false,
            connectionLost = true,
        )
        val resolved = resolveApprovalDetailReadState(ApprovalScreenReadState.Authoritative, homeState)
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = null,
                        inbox = InboxUiState(readState = ApprovalScreenReadState.Authoritative),
                        nowMs = 1_765_000_000_000L,
                        dispatch = {},
                        onBack = {},
                        readStateOverride = resolved,
                        onRetry = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("승인 서버에 연결할 수 없습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed()
        composeRule.onAllNodesWithText("이 확인 요청은 더 이상 대기 중이 아닙니다").assertCountEquals(0)
    }
}
