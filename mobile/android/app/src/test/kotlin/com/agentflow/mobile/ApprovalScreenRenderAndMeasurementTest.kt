package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OutboundSendPreview
import com.agentflow.mobile.core.model.SkillScriptApproval
import com.agentflow.mobile.core.model.SkillScriptFile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.BoardScreen
import java.io.File
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ApprovalScreenRenderAndMeasurementTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val nowMs = 1797077679232L

    private fun sampleHost() = HostProfile(
        id = "pair-desk",
        displayName = "desk.tail9f.ts.net",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
    )

    private fun sampleApproval() = BotApprovalItem(
        approvalId = "apr-send-1",
        botId = "bot-slack",
        botDisplayName = "Slack Bot",
        runId = "run-1",
        actionId = "slack.send",
        descriptor = ActionDescriptor(
            toolName = "slack.send",
            actionClass = ActionClass.SEND,
            target = "C_TEST",
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            reversible = false,
            tainted = false,
        ),
        botProseNote = "README.md 변경 요약 메시지를 전송합니다.",
        createdAtEpochMs = 1797077379232L,
        expiresAtEpochMs = 1797078279232L,
        cardId = "apr:apr-send-1",
        sendPreview = OutboundSendPreview(
            connectorId = "conn-slack",
            kind = ExternalConnectorKind.SLACK,
            accountLabel = "workspace-a",
            recipientsOrTarget = persistentListOf("C_TEST"),
            bodyPreview = "로그인 화면 문구 수정 검토 요청",
            payloadSha256 = "a".repeat(64),
        ),
    )

    private fun snapshotWithFeed(feedState: ApprovalFeedState): DeskSnapshot {
        val approvals = (feedState as? ApprovalFeedState.Loaded)?.items.orEmpty()
        return DeskSnapshot(
            serverVersion = "0.8.0",
            generatedAt = "2026-12-12T12:14:39Z",
            estop = EstopState(active = false),
            bots = emptyList(),
            approvals = approvals,
            rooms = emptyList(),
            boardCards = DeskMappers.mapBoard(null, approvals, nowMs),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            approvalFeedState = feedState,
        )
    }

    @Test
    fun boardScreenSeparatesForbiddenServerErrorOfflineAndAuthoritativeEmpty() {
        var darkTheme by mutableStateOf(true)
        var homeState by mutableStateOf(
            HomeUiState(
                activeHost = sampleHost(),
                snapshot = snapshotWithFeed(
                    ApprovalFeedState.Error(
                        kind = ApprovalReadFailureKind.FORBIDDEN,
                        message = "승인 요청을 볼 권한이 없습니다. 연결된 기기의 권한을 확인하세요.",
                        httpStatus = 403,
                    ),
                ),
            ),
        )
        var retryClicks = 0

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    BoardScreen(
                        state = homeState,
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = nowMs,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = {},
                        onRetry = { retryClicks++ },
                        onOpenPairing = {},
                    )
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText("확인").assertIsDisplayed()
            composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
            composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
            composeRule.onNodeWithText("승인 요청 권한이 없습니다").assertIsDisplayed()
            composeRule.onNodeWithText("다시 시도").assertIsDisplayed()
        }
        composeRule.onNodeWithText("다시 시도").performClick()
        assertEquals(1, retryClicks)

        homeState = homeState.copy(
            snapshot = snapshotWithFeed(
                ApprovalFeedState.Error(
                    kind = ApprovalReadFailureKind.SERVER_ERROR,
                    message = "서버 오류로 승인 요청을 불러오지 못했습니다 (HTTP 500). 잠시 후 다시 시도하세요.",
                    httpStatus = 500,
                ),
            ),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인").assertIsDisplayed()
        composeRule.onAllNodesWithText("확인 0").assertCountEquals(0)
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        composeRule.onNodeWithText("승인 요청을 불러오지 못했습니다").assertIsDisplayed()

        homeState = homeState.copy(
            snapshot = snapshotWithFeed(
                ApprovalFeedState.Error(
                    kind = ApprovalReadFailureKind.OFFLINE,
                    message = "서버에 연결할 수 없어 승인 요청을 확인하지 못했습니다. 연결을 확인하고 다시 시도하세요.",
                ),
            ),
        )
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        composeRule.onNodeWithText("승인 서버에 연결할 수 없습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed()
        composeRule.onAllNodesWithTag("host-connection-line").assertCountEquals(0)

        homeState = homeState.copy(
            errorMessage = "unexpected end of stream on http://127.0.0.1:19136/api/snapshot",
            connectionLost = true,
            failedLoads = 2,
            snapshot = null,
        )
        composeRule.onNodeWithText("확인 목록을 불러오지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed()
        composeRule.onNodeWithText("기기 연결").assertIsDisplayed()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertDoesNotExist()
        composeRule.onNodeWithText("unexpected end of stream", substring = true).assertDoesNotExist()
        composeRule.onAllNodesWithTag("host-connection-line").assertCountEquals(0)

        homeState = homeState.copy(snapshot = snapshotWithFeed(ApprovalFeedState.Loaded(emptyList())))
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("host-connection-line").assertCountEquals(1)
        composeRule.onNodeWithText("연결이 끊겼어요").assertIsDisplayed()
        composeRule.onNodeWithText("최신 상태를 받지 못했습니다").assertDoesNotExist()
        composeRule.onNodeWithText("승인 서버에 연결할 수 없습니다").assertDoesNotExist()
        composeRule.onAllNodesWithText("확인할 항목이 없습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("unexpected end of stream", substring = true).assertCountEquals(0)
        composeRule.onNodeWithText("다시 시도").assertDoesNotExist()
        composeRule.onNodeWithText("다시 연결").assertIsDisplayed().performClick()
        assertEquals(2, retryClicks)

        homeState = homeState.copy(
            errorMessage = null,
            connectionLost = false,
            failedLoads = 0,
            snapshot = snapshotWithFeed(ApprovalFeedState.Loaded(emptyList())),
        )
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("host-connection-line").assertCountEquals(0)
        composeRule.onNodeWithText("확인").assertIsDisplayed()
        composeRule.onNodeWithText("확인할 항목이 없습니다").assertIsDisplayed()

        homeState = homeState.copy(snapshot = snapshotWithFeed(ApprovalFeedState.Loaded(listOf(sampleApproval()))))
        composeRule.waitForIdle()
        composeRule.onNodeWithText("확인").assertIsDisplayed()
        composeRule.onNodeWithText("slack.send → C_TEST").assertIsDisplayed()
    }

    @Test
    fun localWriteHeadingNamesTheVerifiedClassNotAFileForScopedAppClicks() {
        val click = sampleApproval().copy(
            descriptor = sampleApproval().descriptor.copy(
                toolName = "computer.click",
                actionClass = ActionClass.fromWire("write_scoped"),
                target = "com.apple.Safari",
            ),
            sendPreview = null,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = click,
                        inbox = InboxUiState(readState = ApprovalScreenReadState.Authoritative),
                        nowMs = nowMs,
                        dispatch = {},
                        onBack = {},
                        onRetry = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText("로컬 쓰기 승인 대기").assertIsDisplayed()
        composeRule.onAllNodesWithText("파일 변경", substring = true).assertCountEquals(0)
    }

    @Test
    fun rejectionExplainsConditionalReworkBeforeOpeningAndDispatchesOnlyOnSubmit() {
        val item = sampleApproval()
        var inbox by mutableStateOf(InboxUiState())
        val intents = mutableListOf<InboxUiIntent>()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                ApprovalScreen(
                    item = item,
                    inbox = inbox,
                    nowMs = nowMs,
                    dispatch = { intent ->
                        intents += intent
                        if (intent is InboxUiIntent.UpdateRejectDraft) {
                            inbox = inbox.copy(rejectDraftById = mapOf(intent.approvalId to intent.reason))
                        }
                    },
                    onBack = {},
                )
            }
        }
        composeRule.onNodeWithText("거절을 누르면 이유를 입력할 수 있습니다. 이어갈 작업이 있으면 보낸 이유가 재작업 지시가 됩니다.")
            .performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("거절 보내기").assertDoesNotExist()
        composeRule.onNodeWithText("거절").performScrollTo().performClick()
        assertTrue(intents.isEmpty())
        composeRule.onNodeWithText("이어갈 작업이 있으면 거절 이유를 재작업 지시로 보냅니다.")
            .performScrollTo().assertIsDisplayed()
        composeRule.onNode(hasSetTextAction()).performScrollTo().performTextInput("파일명을 확인해 주세요")
        composeRule.waitForIdle()
        assertEquals("파일명을 확인해 주세요", inbox.rejectDraftById[item.approvalId])
        assertTrue(intents.none { it is InboxUiIntent.RequestDecision })
        composeRule.onNodeWithText("거절 보내기").performScrollTo().performClick()
        assertEquals(
            listOf(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)),
            intents.filterIsInstance<InboxUiIntent.RequestDecision>(),
        )
    }

    @Test
    fun approvalScreenSeparatesReadStatesAndMeasuresBoundsForDesignAudit() {
        var darkTheme by mutableStateOf(true)
        var currentItem by mutableStateOf<BotApprovalItem?>(sampleApproval())
        var readState by mutableStateOf<ApprovalScreenReadState>(ApprovalScreenReadState.Authoritative)

        var retryClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = currentItem,
                        inbox = InboxUiState(readState = readState),
                        nowMs = nowMs,
                        dispatch = {},
                        onBack = {},
                        onRetry = { retryClicks++ },
                    )
                }
            }
        }

        val measurements = mutableListOf<String>()
        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            val themeLabel = if (isDark) "dark" else "light"
            val titleBounds = composeRule.onNodeWithText("확인 요청").getUnclippedBoundsInRoot()
            val approveBounds = composeRule.onNodeWithText("승인").performScrollTo().getUnclippedBoundsInRoot()
            composeRule.onNodeWithText("이어갈 작업이 있으면", substring = true).performScrollTo().assertIsDisplayed()
            val rejectBounds = composeRule.onNodeWithText("거절").performScrollTo().getUnclippedBoundsInRoot()
            composeRule.onNodeWithText("로그인 화면 문구 수정 검토 요청").performScrollTo().assertIsDisplayed()
            assertTrue(titleBounds.right.value <= 360.5f)
            assertTrue(approveBounds.right.value <= 360.5f)
            assertTrue(rejectBounds.right.value <= 360.5f)
            assertTrue(approveBounds.bottom.value - approveBounds.top.value >= 44f)
            assertTrue(rejectBounds.bottom.value - rejectBounds.top.value >= 44f)
            measurements += """{"theme":"$themeLabel","title":{"left":${titleBounds.left.value},"top":${titleBounds.top.value},"right":${titleBounds.right.value},"bottom":${titleBounds.bottom.value}},"approveButton":{"left":${approveBounds.left.value},"top":${approveBounds.top.value},"right":${approveBounds.right.value},"bottom":${approveBounds.bottom.value},"height":${approveBounds.bottom.value - approveBounds.top.value},"width":${approveBounds.right.value - approveBounds.left.value}},"rejectButton":{"left":${rejectBounds.left.value},"top":${rejectBounds.top.value},"right":${rejectBounds.right.value},"bottom":${rejectBounds.bottom.value},"height":${rejectBounds.bottom.value - rejectBounds.top.value},"width":${rejectBounds.right.value - rejectBounds.left.value}}}"""
        }

        val dumpPath = System.getenv("AF_DUMP_APPROVAL_BOUNDS_PATH")
            ?: System.getProperty("agentflow.dumpApprovalBoundsPath")
        if (!dumpPath.isNullOrBlank()) {
            val outFile = File(dumpPath)
            outFile.parentFile?.mkdirs()
            outFile.writeText("[\n${measurements.joinToString(",\n")}\n]\n")
        }

        currentItem = null
        readState = ApprovalScreenReadState.Loading
        composeRule.waitForIdle()
        composeRule.onNodeWithText("승인 요청을 불러오는 중입니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText("이 확인 요청은 더 이상 대기 중이 아닙니다").assertCountEquals(0)

        readState = ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.FORBIDDEN,
            message = "승인 요청을 볼 권한이 없습니다.",
            httpStatus = 403,
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithText("승인 요청 권한이 없습니다").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, retryClicks)
        composeRule.onAllNodesWithText("이 확인 요청은 더 이상 대기 중이 아닙니다").assertCountEquals(0)

        readState = ApprovalScreenReadState.Authoritative
        composeRule.waitForIdle()
        composeRule.onNodeWithText("이 확인 요청은 더 이상 대기 중이 아닙니다").assertIsDisplayed()
    }

    @Test
    fun approvalPanelDisablesActionsWhenApprovalIsInTerminalConflictSet() {
        val item = sampleApproval()
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = item,
                        inbox = InboxUiState(
                            readState = ApprovalScreenReadState.Authoritative,
                            terminalApprovalIds = setOf(item.approvalId),
                        ),
                        nowMs = nowMs,
                        dispatch = {},
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("이미 처리되었거나 만료되어 다시 실행할 수 없습니다.", substring = true)
            .performScrollTo()
            .assertIsDisplayed()
        composeRule.onNodeWithText("승인").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("거절").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("이어갈 작업이 있으면", substring = true).assertDoesNotExist()
    }

    @Test
    fun skillScriptApprovalCardMatchesCopyGuardsDoubleTapAndHidesButtonsWhenReadOnly() {
        val item = sampleApproval().copy(
            approvalId = "apr-script-1",
            botId = "bot-a",
            botDisplayName = "Script Bot",
            actionId = "skill_script:sk-script",
            descriptor = ActionDescriptor(
                toolName = "skill_script",
                actionClass = ActionClass.WRITE_LOCAL,
                target = "Script Skill",
                payloadSha256 = "d".repeat(64),
                policyEpoch = 2,
                reversible = false,
                tainted = true,
            ),
            botProseNote = "",
            sendPreview = null,
            skillScript = SkillScriptApproval(
                skillId = "sk-script",
                skillName = "Script Skill",
                treeSha256 = "e".repeat(64),
                files = persistentListOf(
                    SkillScriptFile(
                        relPath = "scripts/run.sh",
                        sha256 = "f".repeat(64),
                        bytes = 7L,
                    ),
                ),
                keptUntil = "content_or_policy_change",
            ),
        )
        var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var inbox by mutableStateOf(InboxUiState(readState = ApprovalScreenReadState.Authoritative))
        val intents = mutableListOf<InboxUiIntent>()

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = item,
                        inbox = inbox,
                        nowMs = nowMs,
                        dispatch = { intents += it },
                        onBack = {},
                        scope = scope,
                    )
                }
            }
        }

        composeRule.onAllNodesWithText("스크립트가 든 스킬을 쓸까요?").assertCountEquals(1)
        composeRule.onNodeWithText("scripts/run.sh").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("7 B").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("내용이 바뀌면 다시 물어봐요").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("할 수 있는 일", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("거절 이유", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("재작업 지시", substring = true).assertCountEquals(0)

        val approveBounds = composeRule.onNodeWithText("승인하고 쓰기").performScrollTo().getUnclippedBoundsInRoot()
        val denyBounds = composeRule.onNodeWithText("쓰지 않기").performScrollTo().getUnclippedBoundsInRoot()
        assertTrue(approveBounds.bottom.value - approveBounds.top.value >= 44f)
        assertTrue(denyBounds.bottom.value - denyBounds.top.value >= 44f)

        composeRule.onNodeWithText("승인하고 쓰기").performScrollTo().performClick()
        composeRule.onNodeWithText("쓰지 않기").performScrollTo().performClick()
        assertEquals(
            listOf(
                InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE),
                InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT),
            ),
            intents,
        )

        inbox = inbox.copy(pendingApprovalIds = setOf(item.approvalId))
        composeRule.waitForIdle()
        composeRule.onNodeWithText("보내는 중").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithText("쓰지 않기").performScrollTo().assertIsNotEnabled()

        inbox = inbox.copy(pendingApprovalIds = emptySet())
        scope = MobileScope.MOBILE_READONLY.wire
        composeRule.waitForIdle()
        composeRule.onNodeWithText("보기만 권한에서는 승인·거절할 수 없습니다.").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("승인하고 쓰기").assertCountEquals(0)
        composeRule.onAllNodesWithText("쓰지 않기").assertCountEquals(0)
    }
}
