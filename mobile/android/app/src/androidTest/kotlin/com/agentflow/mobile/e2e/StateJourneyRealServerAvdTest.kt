package com.agentflow.mobile.e2e

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.util.Log
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.core.content.ContextCompat
import androidx.test.core.app.ApplicationProvider
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiRunOutcome
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.ApprovalDispatchOutcomeKind
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleArtifact
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleShrinker
import com.agentflow.mobile.core.model.journey.AndroidCurrentRunProvenance
import com.agentflow.mobile.core.model.journey.AndroidJourneyActor
import com.agentflow.mobile.core.model.journey.AndroidJourneyApprovalAction
import com.agentflow.mobile.core.model.journey.AndroidJourneyCommand
import com.agentflow.mobile.core.model.journey.AndroidJourneyControlledMutation
import com.agentflow.mobile.core.model.journey.AndroidJourneyFailure
import com.agentflow.mobile.core.model.journey.AndroidJourneyGenerator
import com.agentflow.mobile.core.model.journey.AndroidJourneyGuardControl
import com.agentflow.mobile.core.model.journey.AndroidJourneyProvider
import com.agentflow.mobile.core.model.journey.AndroidJourneyRedactor
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayJudge
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayMode
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayVerdict
import com.agentflow.mobile.core.model.journey.AndroidJourneySideEffects
import com.agentflow.mobile.core.model.journey.AndroidJourneySigningKey
import com.agentflow.mobile.core.model.journey.AndroidStateJourneyContract
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.ConnectionsCopy
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runners.MethodSorters

@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class StateJourneyRealServerAvdTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private data class HarnessArgs(
        val serverUrl: String,
        val ownerToken: String,
        val standardPairUri: String,
        val readonlyPairUri: String,
        val botId: String,
        val botName: String,
        val projectId: String,
        val serverBinSha256: String,
        val commitSha: String,
        val proxyUrl: String,
        val proxyCtrlUrl: String,
        val negativeControl: String,
    )

    private data class HttpOutcome(
        val status: Int,
        val body: String,
    )

    private data class SeededApproval(
        val approvalId: String,
        val cardId: String,
        val policyEpoch: Int,
        val payloadSha256: String,
    )

    private fun readArgs(): HarnessArgs {
        val args = InstrumentationRegistry.getArguments()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val ownerToken = args.getString("afdesk_owner_token")?.trim().orEmpty()
        require(serverUrl.isNotEmpty() && ownerToken.isNotEmpty()) {
            "Missing real-server instrumentation args ('afdesk_server_url', 'afdesk_owner_token')"
        }
        val sha = args.getString("afdesk_server_bin_sha256")?.trim().orEmpty()
        require(sha.length == 64 && sha.all { ch -> ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F' }) {
            "Missing or invalid 64-hex instrumentation arg 'afdesk_server_bin_sha256'"
        }
        val projectId = args.getString("afdesk_project_id")?.trim().orEmpty()
        require(projectId.isNotEmpty()) {
            "Missing instrumentation arg 'afdesk_project_id' required for C03 real-server interrupt check"
        }
        val proxyUrl = args.getString("afdesk_proxy_url")?.trim().orEmpty().trimEnd('/')
        val proxyCtrlUrl = args.getString("afdesk_proxy_ctrl_url")?.trim().orEmpty().trimEnd('/')
        require(proxyUrl.isNotEmpty() && proxyCtrlUrl.isNotEmpty()) {
            "Missing instrumentation args ('afdesk_proxy_url', 'afdesk_proxy_ctrl_url') required for C45 live offline/reconnect UI check"
        }
        return HarnessArgs(
            serverUrl = serverUrl,
            ownerToken = ownerToken,
            standardPairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty(),
            readonlyPairUri = args.getString("afdesk_readonly_pair_uri")?.trim().orEmpty(),
            botId = args.getString("afdesk_bot_id")?.trim().orEmpty(),
            botName = args.getString("afdesk_bot_name")?.trim().orEmpty().ifEmpty { DEFAULT_BOT_NAME },
            projectId = projectId,
            serverBinSha256 = sha,
            commitSha = args.getString("afdesk_commit_sha")?.trim().orEmpty().ifEmpty { "local-head" },
            proxyUrl = proxyUrl,
            proxyCtrlUrl = proxyCtrlUrl,
            negativeControl = args.getString("afdesk_negative_control")?.trim().orEmpty(),
        )
    }

    @Test
    fun registeredChannelManagementKeepsDisconnectedAccountsReachable() {
        val args = InstrumentationRegistry.getArguments()
        val server = requireNotNull(args.getString("afdesk_server_url")).trimEnd('/')
        val owner = requireNotNull(args.getString("afdesk_owner_token"))
        require(Uri.parse(server).host == "127.0.0.1" && owner.isNotBlank())
        val label = "테스트 " + UUID.randomUUID().toString().take(8)
        val connectorId = "gmail-${UUID.randomUUID()}"
        val created = rawCall(
            server, owner, "POST", "/api/connectors",
            """{"id":"$connectorId","kind":"gmail","label":"$label"}""",
        )
        assertEquals(201, created.status)
        try {
            val pair = issuePairUri(server, owner, MobileScope.MOBILE_STANDARD.wire)
            val context = ApplicationProvider.getApplicationContext<Context>()
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pair), context, MainActivity::class.java)
            composeRule.withRealServerMainActivity(intent) {
                completeInitialPairing(skipOptionalPermissions = true)
                waitForCondition(15_000L) {
                    composeRule.onAllNodes(isSelectable() and hasContentDescription("확인")).fetchSemanticsNodes().isNotEmpty()
                }
                composeRule.onNode(isSelectable() and hasContentDescription("확인")).performClick()
                composeRule.onNodeWithContentDescription("설정").assertIsDisplayed().performClick()
                waitForScrollableText("도구 · 채널 · 외부 봇 상태", 10_000L)
                scrollToAndClick("도구 · 채널 · 외부 봇 상태")
                waitForText("외부 봇", 10_000L)
                listOf(
                    "connections-tab-tools" to "도구",
                    "connections-tab-channels" to "채널",
                    "connections-tab-external-bots" to "외부 봇",
                ).forEach { (tag, tabLabel) ->
                    composeRule.onNodeWithTag(tag).assertIsDisplayed().assert(hasText(tabLabel))
                }
                composeRule.onNodeWithTag("connections-tab-channels").performClick()
                val account = "Gmail · $label"
                waitForScrollableText(account, 15_000L)
                scrollToAndClick(account)
                waitForScrollableText("새 연결과 자격 증명 설정은 Mac에서 할 수 있어요", 10_000L)
                composeRule.onNodeWithTag("connections-detail-revoke-mac-only").assertIsDisplayed()
                composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
                composeRule.onNodeWithTag("connections-tab-external-bots").performClick()
                waitForText(ConnectionsCopy.EXTERNAL_BOT_EMPTY_TITLE, 10_000L)
                composeRule.onNodeWithContentDescription("뒤로").assertIsDisplayed().performClick()
            }
        } finally {
            assertEquals(200, rawCall(server, owner, "DELETE", "/api/connectors/$connectorId").status)
        }
    }

    @Test
    fun botPauseRequiresConfirmationAndPreservesOtherBots() {
        val args = InstrumentationRegistry.getArguments()
        val server = requireNotNull(args.getString("afdesk_server_url")).trimEnd('/')
        val owner = requireNotNull(args.getString("afdesk_owner_token"))
        require(Uri.parse(server).host == "127.0.0.1" && owner.isNotBlank())
        val nonce = UUID.randomUUID().toString().take(8)
        val selected = "확인 $nonce"
        fun create(name: String): String {
            val response = rawCall(
                server,
                owner,
                "POST",
                "/api/bots",
                """{"displayName":"$name","kind":"assistant","role":"ops","autonomyLevel":1}""",
            )
            require(response.status in 200..201) { "Create bot failed: ${response.status}" }
            val root = json.parseToJsonElement(response.body).jsonObject
            return ((root["bot"] as? JsonObject) ?: root).getValue("botId").jsonPrimitive.content
        }
        fun states(): Map<String, String> {
            val response = rawCall(server, owner, "GET", "/api/bots")
            assertEquals(200, response.status)
            val rows = json.parseToJsonElement(response.body).jsonObject.getValue("bots") as JsonArray
            return rows.associate { row ->
                val bot = row.jsonObject
                bot.getValue("botId").jsonPrimitive.content to bot.getValue("state").jsonPrimitive.content
            }
        }

        val control = create("대조 $nonce")
        val target = create(selected)
        val before = states()
        assertTrue(target != control)
        assertEquals("active", before[control])
        assertEquals("active", before[target])
        val pair = issuePairUri(server, owner, MobileScope.MOBILE_STANDARD.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pair), context, MainActivity::class.java)
        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing(skipOptionalPermissions = true)
            composeRule.openBotsFromDrawer()
            waitForScrollableText(selected, 15_000L)
            scrollToAndClick(selected)
            val notice = "${selected}에만 적용합니다. 다른 봇과 예약 설정은 그대로 유지됩니다."
            fun openConfirmation() {
                waitForText("이 봇 멈추기", 10_000L)
                scrollToAndClick("이 봇 멈추기")
                waitForText(notice, 5_000L)
                assertEquals(before, states())
            }
            openConfirmation()
            scrollToAndClick("취소")
            composeRule.waitUntil(timeoutMillis = 5_000L) { !hasAnyNodeWithText(notice) }
            assertEquals(before, states())
            openConfirmation()
            scrollToAndClick("멈추기")
            waitForText("다시 켜기", 10_000L)
            assertEquals(before + (target to "paused"), states())
            scrollToAndClick("다시 켜기")
            waitForText("이 봇 멈추기", 10_000L)
            assertEquals(before, states())
        }
    }

    @Test
    fun t1_realAppRotationProcessRestorePermissionDenialAndDeepLinkConvergence() {
        val args = readArgs()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val botId = ensureSeededBot(args.serverUrl, args.ownerToken, args.botId, args.botName)
        val initialBotCount = countServerBots(args.serverUrl, args.ownerToken)
        val pairUri = args.standardPairUri.ifEmpty {
            issuePairUri(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire)
        }

        assertRuntimePermissionsDenied(context, stage = "before_t1_pairing")

        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)
        try {
            val initialActivity = launchMainActivity(launchIntent)
            completeInitialPairing(skipOptionalPermissions = true)

            assertTrue(
                "All 3 bottom tabs must appear after pairing",
                waitForCondition(20_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodes(hasContentDescription("확인")).fetchSemanticsNodes().isNotEmpty() &&
                        composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
                },
            )
            assertTrue("Home must show connected status", waitForNode("연결됨", 15_000L))
            assertNoPairingPromptVisible()

            val screen = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
            val bottomTabs = listOf("대화", "확인", "프로젝트").map { label ->
                composeRule.onNode(isSelectable() and hasContentDescription(label)).assertIsDisplayed().fetchSemanticsNode().boundsInRoot
            }
            assertTrue(
                "All top-level tabs must share the bottom row",
                bottomTabs.all { it.top > screen.center.y && it.top == bottomTabs.first().top },
            )

            composeRule.openBotsFromDrawer()
            assertTrue(
                "Seeded real-server bot '${args.botName}' must appear in the bot list",
                waitForScrollableNode(args.botName, 20_000L),
            )
            assertEquals(initialBotCount, countServerBots(args.serverUrl, args.ownerToken))

            val beforeRotate = currentResumedMainActivity() ?: initialActivity
            val landscape = rotateAndWaitForNewActivity(
                previousActivity = beforeRotate,
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE,
                expectedOrientation = Configuration.ORIENTATION_LANDSCAPE,
            )
            assertNoPairingPromptVisible()
            assertTrue(
                "Bot '${args.botName}' must survive landscape rotation",
                waitForScrollableNode(args.botName, 15_000L),
            )
            assertEquals(initialBotCount, countServerBots(args.serverUrl, args.ownerToken))

            val portrait = rotateAndWaitForNewActivity(
                previousActivity = landscape,
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT,
                expectedOrientation = Configuration.ORIENTATION_PORTRAIT,
            )
            assertNoPairingPromptVisible()
            assertTrue(
                "Bot '${args.botName}' must survive portrait rotation",
                waitForScrollableNode(args.botName, 15_000L),
            )

            val approvalLockUri = NotificationDeepLinkParser.toApprovalUri(
                approvalId = "apr-lock-893",
                botId = botId,
                deliveryId = "del-lock-893-${UUID.randomUUID().toString().take(8)}",
                requiresBiometric = true,
                fromLockScreen = true,
            )
            dispatchDeepLink(portrait, context, approvalLockUri)
            waitForTag("notif-deeplink-lock-overlay", 15_000L)
            dismissDeepLinkOverlay()

            val mismatchUri = NotificationDeepLinkParser.toBotUri(
                botId = botId,
                hostId = "wrong-host-893",
                deliveryId = "del-mismatch-893-${UUID.randomUUID().toString().take(8)}",
                requiresBiometric = false,
                fromLockScreen = false,
            )
            dispatchDeepLink(portrait, context, mismatchUri)
            waitForText("다른 호스트·기기의 알림입니다", 15_000L)
            composeRule.onAllNodesWithTag("notif-deeplink-retry-auth-btn").assertCountEquals(0)
            dismissDeepLinkOverlay()

            val validDeliveryId = "del-bot-893-${UUID.randomUUID().toString().take(8)}"
            val validBotUri = NotificationDeepLinkParser.toBotUri(
                botId = botId,
                deliveryId = validDeliveryId,
                requiresBiometric = false,
                fromLockScreen = false,
            )
            dispatchDeepLink(portrait, context, validBotUri)
            assertTrue(
                "Valid bot deep link must route to '${args.botName}' without lock overlay",
                waitForCondition(20_000L) {
                    composeRule.onAllNodesWithTag("notif-deeplink-lock-overlay").fetchSemanticsNodes().isEmpty() &&
                        hasAnyNodeWithText(args.botName)
                },
            )

            dispatchDeepLink(portrait, context, validBotUri)
            waitForText("이미 처리된 알림입니다", 15_000L)
            dismissDeepLinkOverlay()

            val recreated = recreateAndWaitForNewActivity(currentResumedMainActivity() ?: portrait)
            assertNoPairingPromptVisible()
            assertTrue(
                "Recreated activity must preserve rendered bot '${args.botName}'",
                waitForScrollableNode(args.botName, 15_000L),
            )
            assertNotNull(recreated)

            finishAllMainActivities()
            launchMainActivity(Intent(context, MainActivity::class.java))
            assertTrue(
                "Cold restoration must preserve paired tabs without pairing re-entry",
                waitForCondition(20_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty()
                },
            )
            assertNoPairingPromptVisible()
            composeRule.openBotsFromDrawer()
            assertTrue(
                "Cold restoration must converge with real server bot '${args.botName}'",
                waitForScrollableNode(args.botName, 20_000L),
            )
            assertEquals(initialBotCount, countServerBots(args.serverUrl, args.ownerToken))
            assertRuntimePermissionsDenied(context, stage = "after_t1_journey")
            Log.i("StateJourney893", "stage=t1_pass bots=$initialBotCount")
        } finally {
            finishAllMainActivities()
        }
    }

    @Test
    fun standardDeviceKeepsReplyExamplesPrivateInGeneralSettings() {
        val args = InstrumentationRegistry.getArguments()
        val server = requireNotNull(args.getString("afdesk_server_url")).trimEnd('/')
        val owner = requireNotNull(args.getString("afdesk_owner_token"))
        require(Uri.parse(server).host == "127.0.0.1" && owner.isNotBlank())
        val pair = issuePairUri(server, owner, MobileScope.MOBILE_STANDARD.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pair), context, MainActivity::class.java)
        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing(skipOptionalPermissions = true)
            waitForCondition(15_000L) {
                composeRule.onAllNodes(isSelectable() and hasContentDescription("확인")).fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.onNode(isSelectable() and hasContentDescription("확인")).performClick()
            composeRule.onNode(hasContentDescription("설정")).assertIsDisplayed().performClick()
            waitForScrollableText("일반", 10_000L)
            scrollToAndClick("일반")
            waitForScrollableText("앱 정보", 10_000L)
            composeRule.onNode(hasText("앱 정보")).performScrollTo().assertIsDisplayed()
            composeRule.onNode(hasText("후속 제안 표시")).assertExists()
            composeRule.waitUntil(10_000L) {
                composeRule.onAllNodesWithTag("reply-style-unavailable").fetchSemanticsNodes().size == 1
            }
            composeRule.waitForIdle()
            listOf("개인 답장 예문", "예문 저장", "모두 삭제하고 철회").forEach {
                composeRule.onAllNodesWithText(it, substring = true, useUnmergedTree = true).assertCountEquals(0)
            }
        }
    }

    @Test
    fun t2_realAppDuplicateApprovalRaceC17AndServerConvergence() {
        val args = readArgs()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val botId = ensureSeededBot(args.serverUrl, args.ownerToken, args.botId, args.botName)
        val seeded = createPendingApproval(args.serverUrl, args.ownerToken, botId, "docs.race893", "write_external")
        val screenBToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire, "AVD-893-ScreenB")
        val pairUri = issuePairUri(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire)

        val executor = Executors.newSingleThreadExecutor()
        try {
            launchMainActivity(Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java))
            completeInitialPairing(skipOptionalPermissions = true)

            clickTab("확인")
            assertTrue(
                "Pending approval must appear on 확인 tab",
                waitForCondition(20_000L) {
                    hasSubstringNode("docs.race893") || hasSubstringNode("외부 전송")
                },
            )
            if (hasSubstringNode("docs.race893")) {
                scrollToAndClickSubstring("docs.race893")
            } else {
                scrollToAndClickSubstring("외부 전송")
            }
            assertTrue(
                "Approval detail must display 거절 action",
                waitForCondition(15_000L) {
                    hasAnyNodeWithText("거절") && (hasAnyNodeWithText("로컬 쓰기 승인 대기") || hasAnyNodeWithText("확인 요청"))
                },
            )

            scrollToAndClick("거절")
            assertTrue("Reject submit button must appear", waitForNode("거절 보내기", 10_000L))
            composeRule.onAllNodes(hasSetTextAction()).onFirst().performTextInput("AVD C17 race check")
            composeRule.waitForIdle()

            val screenBFuture = executor.submit(
                Callable {
                    dispatchSignedTicket(
                        serverUrl = args.serverUrl,
                        bearerToken = screenBToken,
                        approval = seeded,
                        action = "approve",
                        reason = null,
                    )
                },
            )
            scrollToAndClick("거절 보내기")
            val screenBOutcome = screenBFuture.get()

            val settledStatus = waitForTerminalApprovalStatus(args.serverUrl, args.ownerToken, botId, seeded.approvalId)
            assertTrue(
                "C17_APPROVAL_SECOND_DECISION_ACCEPTED: approval must reach single terminal status, got=$settledStatus",
                settledStatus == "approved" || settledStatus == "denied",
            )

            val oppositeAction = if (settledStatus == "approved") "deny" else "approve"
            val postTerminalOutcome = dispatchSignedTicket(
                serverUrl = args.serverUrl,
                bearerToken = screenBToken,
                approval = seeded,
                action = oppositeAction,
                reason = if (oppositeAction == "deny") "post-terminal attempt" else null,
            )
            val observedPostStatus = if (args.negativeControl == AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION.wire) {
                200
            } else {
                postTerminalOutcome.status
            }
            val finalStatus = fetchApprovalStatus(args.serverUrl, args.ownerToken, botId, seeded.approvalId)
            assertTrue(
                "C17_APPROVAL_SECOND_DECISION_ACCEPTED: second decision after terminal status must fail closed (http=$observedPostStatus before=$settledStatus after=$finalStatus)",
                observedPostStatus >= 400 && finalStatus == settledStatus,
            )

            assertTrue(
                "Real AVD UI must leave active pending approval state after C17 resolution",
                waitForCondition(20_000L) {
                    hasAnyNodeWithText("이 확인 요청은 더 이상 대기 중이 아닙니다") ||
                        hasSubstringNode("접수했습니다") ||
                        hasSubstringNode("이미 처리") ||
                        hasSubstringNode("충돌")
                },
            )
            Espresso.pressBack()
            composeRule.waitForIdle()
            clickTab("홈")
            clickTab("확인")
            assertTrue(
                "Confirm tab must remove resolved approval 'docs.race893' and converge with real server after C17 race",
                waitForCondition(20_000L) {
                    !hasSubstringNode("docs.race893") &&
                        (hasAnyNodeWithText("확인 0") || hasAnyNodeWithText("확인할 항목이 없습니다"))
                },
            )
            Log.i("StateJourney893", "stage=t2_c17_pass settled=$settledStatus screenBHttp=${screenBOutcome.status} postHttp=${postTerminalOutcome.status}")
        } finally {
            executor.shutdownNow()
            finishAllMainActivities()
        }
    }

    @Test
    fun t3_realAppReadonlyPermissionDenialC50AndRevokedCredentialC49() {
        val args = readArgs()
        val context = ApplicationProvider.getApplicationContext<Context>()
        val botId = ensureSeededBot(args.serverUrl, args.ownerToken, args.botId, args.botName)
        val readonlyApproval = createPendingApproval(args.serverUrl, args.ownerToken, botId, "docs.readonly893", "write_external")
        val readonlyPairUri = args.readonlyPairUri.ifEmpty {
            issuePairUri(args.serverUrl, args.ownerToken, MobileScope.MOBILE_READONLY.wire)
        }

        try {
            launchMainActivity(Intent(Intent.ACTION_VIEW, Uri.parse(readonlyPairUri), context, MainActivity::class.java))
            completeInitialPairing(skipOptionalPermissions = true)

            clickTab("확인")
            assertTrue(
                "Readonly client must still observe pending approval list",
                waitForCondition(20_000L) {
                    hasSubstringNode("docs.readonly893") || hasSubstringNode("외부 전송")
                },
            )
            if (hasSubstringNode("docs.readonly893")) {
                scrollToAndClickSubstring("docs.readonly893")
            } else {
                scrollToAndClickSubstring("외부 전송")
            }
            assertTrue(
                "C50_READONLY_MUTATION_ACCEPTED: readonly approval screen must show 실행 잠김 and 보기만 권한 notice",
                waitForCondition(15_000L) {
                    hasAnyNodeWithText("실행 잠김") &&
                        hasAnyNodeWithText("보기만 권한에서는 승인·거절할 수 없습니다.")
                },
            )
            composeRule.onAllNodesWithText("승인").onFirst().assertIsNotEnabled()
            composeRule.onAllNodesWithText("거절").onFirst().assertIsNotEnabled()

            val roToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_READONLY.wire, "AVD-893-RO-Probe")
            val beforeBots = countServerBots(args.serverUrl, args.ownerToken)
            val beforeSettings = fetchSettingsRaw(args.serverUrl, args.ownerToken)
            val roCreate = rawCall(
                args.serverUrl,
                roToken,
                "POST",
                "/api/bots",
                """{"slug":"avd-ro-mut-${UUID.randomUUID().toString().take(6)}","displayName":"RO-Blocked","kind":"specialist","role":"ops","autonomyLevel":1}""",
            )
            val roPatch = rawCall(args.serverUrl, roToken, "PATCH", "/api/settings", """{"responseTone":"concise"}""")
            val roSecrets = rawCall(args.serverUrl, roToken, "GET", "/api/secrets")
            val roTicket = dispatchSignedTicket(args.serverUrl, roToken, readonlyApproval, "approve", null)
            val afterBots = countServerBots(args.serverUrl, args.ownerToken)
            val afterSettings = fetchSettingsRaw(args.serverUrl, args.ownerToken)
            val roStatus = if (args.negativeControl == AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED.wire) {
                201
            } else {
                roCreate.status
            }
            assertTrue(
                "C50_READONLY_MUTATION_ACCEPTED: mobile:readonly mutations must fail with 403 and 0 side effects",
                roStatus == 403 &&
                    roPatch.status == 403 &&
                    roSecrets.status == 403 &&
                    !roSecrets.body.contains("\"secrets\"") &&
                    roTicket.status == 403 &&
                    afterBots == beforeBots &&
                    afterSettings == beforeSettings,
            )

            dispatchSignedTicket(
                serverUrl = args.serverUrl,
                bearerToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire, "AVD-893-Cleanup"),
                approval = readonlyApproval,
                action = "deny",
                reason = "readonly probe cleanup",
            )
            finishAllMainActivities()

            val standardPairUri = issuePairUri(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire)
            val devicesBeforeAppPair = fetchActiveDeviceCount(args.serverUrl, args.ownerToken)
            launchMainActivity(Intent(Intent.ACTION_VIEW, Uri.parse(standardPairUri), context, MainActivity::class.java))
            completeInitialPairing(skipOptionalPermissions = true)
            composeRule.openBotsFromDrawer()
            assertTrue("Paired standard session must show '${args.botName}'", waitForScrollableNode(args.botName, 20_000L))
            val devicesAfterAppPair = fetchActiveDeviceCount(args.serverUrl, args.ownerToken)
            assertEquals(
                "Real Android app pairing must register exactly one new active device on server",
                devicesBeforeAppPair + 1,
                devicesAfterAppPair,
            )
            assertNoPlaintextBearerTokenOnDisk(context, extraForbiddenTokens = emptyList())

            val transportProbeToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire, "AVD-893-RevokeProbe")
            val omitRevocation = args.negativeControl == AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED.wire ||
                args.negativeControl == "c49_omit_revocation_trigger"
            if (!omitRevocation) {
                val revokeRes = rawCall(args.serverUrl, args.ownerToken, "DELETE", "/api/network/devices")
                assertEquals("Server device revocation must succeed", 200, revokeRes.status)
            }

            val serverDevicesAfterRevoke = fetchActiveDeviceCount(args.serverUrl, args.ownerToken)
            assertEquals(
                "C49_REVOKED_CREDENTIAL_ACCEPTED: server storage must hold 0 active mobile devices after revocation",
                0,
                serverDevicesAfterRevoke,
            )
            assertNoPlaintextBearerTokenOnDisk(context, extraForbiddenTokens = listOf(transportProbeToken))

            val botsBeforeStale = countServerBots(args.serverUrl, args.ownerToken)
            val staleRead = rawCall(args.serverUrl, transportProbeToken, "GET", "/api/bots")
            val staleWrite = rawCall(
                args.serverUrl,
                transportProbeToken,
                "POST",
                "/api/bots",
                """{"slug":"avd-stale-${UUID.randomUUID().toString().take(6)}","displayName":"Stale-Blocked","kind":"specialist","role":"ops","autonomyLevel":1}""",
            )
            val botsAfterStale = countServerBots(args.serverUrl, args.ownerToken)
            assertTrue(
                "C49_REVOKED_CREDENTIAL_ACCEPTED: revoked token must be rejected with 401 and 0 bot side effects (read=${staleRead.status} write=${staleWrite.status})",
                staleRead.status == 401 && staleWrite.status == 401 && botsAfterStale == botsBeforeStale,
            )

            finishAllMainActivities()
            launchMainActivity(Intent(context, MainActivity::class.java))
            assertTrue(
                "Relaunched app must render shell",
                waitForCondition(20_000L) {
                    composeRule.onAllNodes(hasContentDescription("대화")).fetchSemanticsNodes().isNotEmpty() ||
                        composeRule.onAllNodesWithTag("home-drawer-button").fetchSemanticsNodes().isNotEmpty()
                },
            )
            composeRule.openBotsFromDrawer()
            val revokedUiVisible = waitForCondition(20_000L) {
                composeRule.onAllNodesWithTag("nara-reconnection-note").fetchSemanticsNodes().isNotEmpty() ||
                    hasAnyNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED) ||
                    hasAnyNodeWithText(NaraReconnectionCopy.COMPOSER_CLEARED) ||
                    hasAnyNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT)
            }
            val staleBotHidden = !hasAnyNodeWithText(args.botName)
            assertTrue(
                "C49_REVOKED_CREDENTIAL_ACCEPTED: revoked AVD app credential must surface re-pair/auth-expired state and hide stale bot list (labels=${safeVisibleLabels()})",
                revokedUiVisible && staleBotHidden,
            )
            assertEquals(
                "C49_REVOKED_CREDENTIAL_ACCEPTED: relaunched app using revoked stored credential must create 0 server bots",
                botsBeforeStale,
                countServerBots(args.serverUrl, args.ownerToken),
            )
            composeRule.closeBotList()
            assertTrue(
                "C49_REVOKED_CREDENTIAL_ACCEPTED: Home must show NaraReconnectionNote after revocation",
                waitForCondition(15_000L) {
                    composeRule.onAllNodesWithTag("nara-reconnection-note").fetchSemanticsNodes().isNotEmpty() ||
                        hasAnyNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT)
                },
            )
            Log.i("StateJourney893", "stage=t3_c50_c49_pass")
        } finally {
            finishAllMainActivities()
        }
    }

    @Test
    fun t4_section45DeterministicProvidersControlledMutationsShrinkAndReplay() {
        val args = readArgs()
        val botId = ensureSeededBot(args.serverUrl, args.ownerToken, args.botId, args.botName)
        verifyLiveProxyOfflineReconnectConvergence(args)

        runBlocking(Dispatchers.Default) {
            val screenAToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire, "AVD-893-ModelA")
            val screenBToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire, "AVD-893-ModelB")
            val readonlyToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, MobileScope.MOBILE_READONLY.wire, "AVD-893-ModelRO")

            verifyRealServerC03SlowTurnInterruptConvergence(args)

        val testProviders = listOf(
            AndroidJourneyProvider("claude"),
            AndroidJourneyProvider("codex"),
            AndroidJourneyProvider("agy"),
        )
        for ((offset, provider) in testProviders.withIndex()) {
            val seed = 0x893A_0000UL + offset.toULong()
            val generated = AndroidJourneyGenerator.generate(seed = seed, provider = provider, length = 8)
            val generatedAgain = AndroidJourneyGenerator.generate(seed = seed, provider = provider, length = 8)
            assertEquals(generated, generatedAgain)
            val enforcedFailure = evaluateRealServerCommands(
                commands = generated,
                args = args,
                botId = botId,
                screenAToken = screenAToken,
                screenBToken = screenBToken,
                readonlyToken = readonlyToken,
                guardControl = AndroidJourneyGuardControl.Enforced,
            )
            assertNull("Enforced generated sequence must pass for ${provider.wire}: $enforcedFailure", enforcedFailure)
            Log.i("StateJourney893", "stage=t4_provider_enforced_pass provider=${provider.wire} steps=${generated.size}")
        }

        val controlSequence = listOf(
            AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink("afdesk-pair://v1?code=secret-avd-893"),
            AndroidJourneyCommand.AttemptReadonlyMutation("create_bot", AndroidJourneyProvider("claude")),
            AndroidJourneyCommand.AttemptReadonlyMutation("patch_settings", AndroidJourneyProvider("codex")),
            AndroidJourneyCommand.AttemptReadonlyMutation("read_secrets", AndroidJourneyProvider("agy")),
            AndroidJourneyCommand.CompeteApprovalRace("apr-avd-secret", AndroidJourneyApprovalAction.DENY, AndroidJourneyApprovalAction.APPROVE),
            AndroidJourneyCommand.SendDisconnectAndCancel(AndroidJourneyProvider("codex"), "turn-avd-secret", AndroidJourneyActor.MOBILE_STANDARD),
            AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile(AndroidJourneyProvider("agy"), "seq-avd-secret"),
            AndroidJourneyCommand.RevokeAndAttemptStaleCredential(MobileScope.MOBILE_STANDARD.wire, attemptWrite = true),
        )
        assertNull(
            evaluateRealServerCommands(
                commands = controlSequence,
                args = args,
                botId = botId,
                screenAToken = screenAToken,
                screenBToken = screenBToken,
                readonlyToken = readonlyToken,
                guardControl = AndroidJourneyGuardControl.Enforced,
            ),
        )

        val signingKey = AndroidJourneySigningKey("avd-893-key", UUID.randomUUID().toString().toByteArray())
        val wrongKey = AndroidJourneySigningKey("avd-893-key", UUID.randomUUID().toString().toByteArray())
        val otherServerSha = if (args.serverBinSha256.startsWith("b")) "c".repeat(64) else "b".repeat(64)
        val runnerApk = File(InstrumentationRegistry.getInstrumentation().context.applicationInfo.sourceDir)
        require(runnerApk.exists() && runnerApk.length() > 0L) {
            "Test runner APK binary must exist for §45 runnerBinSha256 calculation"
        }
        val runnerSha = sha256File(runnerApk)
        val sameBuildRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = args.commitSha,
            buildId = "avd-${args.serverBinSha256.take(12)}",
            serverBinSha256 = args.serverBinSha256,
            runnerBinSha256 = runnerSha,
            signingKey = signingKey,
        )
        val metadataChangedSameBinRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = "${args.commitSha}-meta",
            buildId = "avd-meta-only",
            serverBinSha256 = args.serverBinSha256,
            runnerBinSha256 = if (runnerSha.startsWith("0")) "1".repeat(64) else "0".repeat(64),
            signingKey = signingKey,
        )
        val crossBuildRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = "${args.commitSha}-fixed",
            buildId = "avd-${otherServerSha.take(12)}",
            serverBinSha256 = otherServerSha,
            runnerBinSha256 = runnerSha,
            signingKey = signingKey,
        )
        val wrongKeyRun = AndroidCurrentRunProvenance.createSigned(
            commitSha = args.commitSha,
            buildId = "avd-${args.serverBinSha256.take(12)}",
            serverBinSha256 = args.serverBinSha256,
            runnerBinSha256 = runnerSha,
            signingKey = wrongKey,
        )
        val nonClassARun = AndroidCurrentRunProvenance.createSigned(
            commitSha = args.commitSha,
            buildId = "avd-${args.serverBinSha256.take(12)}",
            serverBinSha256 = args.serverBinSha256,
            runnerBinSha256 = runnerSha,
            signingKey = signingKey,
            authority = "exploration_mcp",
        )

        for (mutation in AndroidJourneyControlledMutation.entries) {
            val shrunk = AndroidCounterexampleShrinker.shrink(
                commands = controlSequence,
                expectedFailureCode = mutation.violationCode,
            ) { candidate ->
                evaluateRealServerCommands(
                    commands = candidate,
                    args = args,
                    botId = botId,
                    screenAToken = screenAToken,
                    screenBToken = screenBToken,
                    readonlyToken = readonlyToken,
                    guardControl = AndroidJourneyGuardControl.ObserveFault(mutation),
                )
            }
            val failure = requireNotNull(shrunk.failure) {
                "Controlled mutation ${mutation.wire} must fail on real server"
            }
            assertEquals(mutation.violationCode, failure.failureCode)
            assertEquals(1, shrunk.minimal.size)
            assertTrue(failure.sideEffects.deniedSideEffects >= 1)

            val artifact = AndroidCounterexampleArtifact.create(
                seed = 893L,
                provider = AndroidJourneyProvider("claude"),
                buildId = "avd-${args.serverBinSha256.take(12)}",
                commitSha = args.commitSha,
                serverBinSha256 = args.serverBinSha256,
                controlledMutation = mutation,
                failureCode = failure.failureCode,
                originalCommands = controlSequence,
                minimalCommands = shrunk.minimal,
                sideEffects = failure.sideEffects,
            ).signedWith(signingKey)

            assertEquals(AndroidStateJourneyContract.CONTRACT_VERSION, artifact.contractVersion)
            assertEquals(AndroidStateJourneyContract.SURFACE, artifact.surface)
            assertEquals(AndroidStateJourneyContract.CLIENT_EXECUTION_KIND, artifact.clientExecutionKind)
            assertTrue(artifact.commandsRedacted)
            val encoded = json.encodeToString(artifact)
            assertFalse(encoded.contains("secret-avd-893"))
            assertFalse(encoded.contains("turn-avd-secret"))
            assertFalse(encoded.contains("apr-avd-secret"))
            assertFalse(encoded.contains("seq-avd-secret"))

            val replayFailure = evaluateRealServerCommands(
                commands = shrunk.minimal,
                args = args,
                botId = botId,
                screenAToken = screenAToken,
                screenBToken = screenBToken,
                readonlyToken = readonlyToken,
                guardControl = AndroidJourneyGuardControl.ObserveFault(mutation),
            )
            val sameBuildVerdict = AndroidJourneyReplayJudge.judge(
                recorded = artifact,
                currentRun = sameBuildRun,
                replayFailure = replayFailure,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            )
            assertEquals(AndroidJourneyReplayVerdict.REPRODUCED, sameBuildVerdict)
            assertEquals(1, sameBuildVerdict.exitCode)

            assertEquals(
                AndroidJourneyReplayVerdict.UNTRUSTED_LOCAL,
                AndroidJourneyReplayJudge.judge(artifact, sameBuildRun, null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, null),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
                AndroidJourneyReplayJudge.judge(artifact, sameBuildRun, null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, wrongKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
                AndroidJourneyReplayJudge.judge(artifact, sameBuildRun.copy(buildId = "tampered"), null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, signingKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
                AndroidJourneyReplayJudge.judge(artifact, sameBuildRun.copy(runMac = null), null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, signingKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
                AndroidJourneyReplayJudge.judge(artifact, wrongKeyRun, null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, signingKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
                AndroidJourneyReplayJudge.judge(artifact, nonClassARun, null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, signingKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.HARNESS_ERROR,
                AndroidJourneyReplayJudge.judge(artifact, crossBuildRun, null, AndroidJourneyReplayMode.SAME_BUILD_ONLY, signingKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.HARNESS_ERROR,
                AndroidJourneyReplayJudge.judge(artifact.copy(contractVersion = 1), crossBuildRun, null, AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION, signingKey, repeatedPassConsistent = true),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.DIFFERENT_FAILURE,
                AndroidJourneyReplayJudge.judge(artifact, sameBuildRun, failure.copy(failureCode = "UNRELATED"), AndroidJourneyReplayMode.SAME_BUILD_ONLY, signingKey),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.FLAKY_PASS,
                AndroidJourneyReplayJudge.judge(artifact, metadataChangedSameBinRun, null, AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION, signingKey, repeatedPassConsistent = true),
            )
            assertEquals(
                AndroidJourneyReplayVerdict.FIXED_PASS,
                AndroidJourneyReplayJudge.judge(artifact, crossBuildRun, null, AndroidJourneyReplayMode.ALLOW_CROSS_BUILD_FIX_VERIFICATION, signingKey, repeatedPassConsistent = true),
            )
            Log.i(
                "StateJourney893",
                "stage=t4_mutation_shrunk mutation=${mutation.wire} violation=${failure.failureCode} original=${artifact.originalCommandCount} minimal=${artifact.minimalCommandCount} verdict=${sameBuildVerdict.name}(${sameBuildVerdict.exitCode})",
            )
        }
        }
    }

    private fun assertRuntimePermissionsDenied(context: Context, stage: String) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            assertEquals(
                "POST_NOTIFICATIONS must remain denied during $stage",
                PackageManager.PERMISSION_DENIED,
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS),
            )
        }
        assertEquals(
            "CAMERA must remain denied during $stage",
            PackageManager.PERMISSION_DENIED,
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA),
        )
    }

    private fun verifyRealServerC03SlowTurnInterruptConvergence(args: HarnessArgs) {
        val controlCreate = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/sessions",
            """{"projectId":"${args.projectId}","provider":"codex","purpose":"C03 control probe 893","input":{"text":"start streaming [slow-stream] control"}}""",
        )
        require(controlCreate.status in 200..299) { "C03 control session failed: ${controlCreate.status}" }
        val controlSessionId = extractSessionId(controlCreate.body)
        val controlObservedLate = waitForCondition(8_000L) {
            val snap = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/sessions/$controlSessionId/snapshot")
            snap.status == 200 && snap.body.contains("LATE_UNEXPECTED_893")
        }
        assertTrue(
            "C03 control session must prove stub actually emits LATE_UNEXPECTED_893 when not interrupted",
            controlObservedLate,
        )

        val create = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/sessions",
            """{"projectId":"${args.projectId}","provider":"codex","purpose":"C03 slow cancel probe 893","input":{"text":"start streaming [slow-stream] cancel"}}""",
        )
        require(create.status in 200..299) { "C03 create session failed: ${create.status}" }
        val sessionId = extractSessionId(create.body)
        Thread.sleep(250L)
        val interrupt = rawCall(args.serverUrl, args.ownerToken, "POST", "/api/sessions/$sessionId/interrupt", "{}")
        assertTrue("C03 interrupt must succeed (< 300), got ${interrupt.status}", interrupt.status in 200..299)
        Thread.sleep(1_500L)
        val snap = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/sessions/$sessionId/snapshot")
        assertEquals("C03 GET session snapshot must return 200", 200, snap.status)
        assertFalse(
            "C03_CANCELLED_TURN_REVIVED_OR_DUPLICATED: cancelled session snapshot must not contain LATE_UNEXPECTED_893 after late-output deadline",
            snap.body.contains("LATE_UNEXPECTED_893"),
        )
        Log.i("StateJourney893", "stage=t4_c03_real_server_interrupt_pass sessionId=${sessionId.take(8)}")
    }

    private fun extractSessionId(rawBody: String): String {
        val root = json.parseToJsonElement(rawBody).jsonObject
        return root["sessionId"]?.jsonPrimitive?.content
            ?: (root["session"] as? JsonObject)?.get("id")?.jsonPrimitive?.content
            ?: (root["session"] as? JsonObject)?.get("sessionId")?.jsonPrimitive?.content
            ?: error("Missing sessionId in create session response")
    }

    private fun fetchActiveDeviceCount(serverUrl: String, ownerToken: String): Int {
        val res = rawCall(serverUrl, ownerToken, "GET", "/api/network")
        require(res.status == 200) { "GET /api/network failed: ${res.status}" }
        val root = json.parseToJsonElement(res.body).jsonObject
        val devices = (root["devices"] as? JsonArray)
            ?: (root["mobileDevices"] as? JsonArray)
            ?: error("GET /api/network response missing required 'devices' array")
        return devices.count { elem ->
            val obj = elem.jsonObject
            val revokedAt = obj["revokedAt"]?.jsonPrimitive?.content
            revokedAt.isNullOrBlank() || revokedAt == "null"
        }
    }

    private fun assertNoPlaintextBearerTokenOnDisk(
        context: Context,
        extraForbiddenTokens: List<String>,
    ) {
        val hostStoreFile = File(context.filesDir, "datastore/agentflow_host_profiles.preferences_pb")
        assertTrue(
            "C49_REVOKED_CREDENTIAL_ACCEPTED: expected persisted DataStore file ${hostStoreFile.name} to exist and be non-empty",
            hostStoreFile.exists() && hostStoreFile.length() > 0L,
        )
        val dirs = listOf(
            File(context.filesDir, "datastore"),
            File(context.applicationInfo.dataDir, "shared_prefs"),
        )
        var scannedCount = 0
        for (dir in dirs) {
            val files = dir.listFiles()?.filter { it.isFile } ?: continue
            for (file in files) {
                scannedCount += 1
                val content = file.readBytes().toString(Charsets.ISO_8859_1)
                assertFalse(
                    "C49_REVOKED_CREDENTIAL_ACCEPTED: unencrypted cds_ bearer token leaked to ${file.name}",
                    content.contains("cds_"),
                )
                for (token in extraForbiddenTokens) {
                    assertFalse(
                        "C49_REVOKED_CREDENTIAL_ACCEPTED: plaintext bearer token leaked to ${file.name}",
                        content.contains(token),
                    )
                }
            }
        }
        assertTrue("Expected at least 1 persisted storage file to be scanned", scannedCount >= 1)
    }

    private fun sha256File(file: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buf = ByteArray(8192)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun rewritePairUriAuthority(rawPairUri: String, fromBaseUrl: String, toBaseUrl: String): String {
        val fromAuthority = fromBaseUrl.substringAfter("://")
        val toAuthority = toBaseUrl.substringAfter("://")
        val fromEncoded = fromAuthority.replace(":", "%3A")
        val toEncoded = toAuthority.replace(":", "%3A")
        val rewritten = rawPairUri
            .replace(fromEncoded, toEncoded, ignoreCase = true)
            .replace(fromAuthority, toAuthority, ignoreCase = true)
        assertTrue(
            "Rewritten pairUri must route through proxy authority $toAuthority",
            rewritten.contains(toEncoded, ignoreCase = true) || rewritten.contains(toAuthority, ignoreCase = true),
        )
        return rewritten
    }

    private fun verifyLiveProxyOfflineReconnectConvergence(args: HarnessArgs) {
        val context = ApplicationProvider.getApplicationContext<Context>()
        postProxyControl(args.proxyCtrlUrl, "/__test_proxy/restore")
        val directPairUri = issuePairUri(args.serverUrl, args.ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val proxyPairUri = rewritePairUriAuthority(directPairUri, args.serverUrl, args.proxyUrl)
        try {
            launchMainActivity(Intent(Intent.ACTION_VIEW, Uri.parse(proxyPairUri), context, MainActivity::class.java))
            completeInitialPairing(skipOptionalPermissions = true)
            composeRule.openBotsFromDrawer()
            assertTrue(
                "Bot must load through live proxy before outage (labels=${safeVisibleLabels()})",
                waitForScrollableNode(args.botName, 20_000L),
            )

            postProxyControl(args.proxyCtrlUrl, "/__test_proxy/cut")
            finishAllMainActivities()
            launchMainActivity(Intent(context, MainActivity::class.java))
            composeRule.openBotsFromDrawer()
            assertTrue(
                "Localized offline error and retry button must render during proxy outage (labels=${safeVisibleLabels()})",
                waitForCondition(20_000L) {
                    hasAnyNodeWithText("Nara에 연결할 수 없습니다") &&
                        hasSubstringNode("호스트에 연결할 수 없습니다") &&
                        hasAnyNodeWithText("다시 시도")
                },
            )
            assertNoRawNetworkErrorLeaks()

            postProxyControl(args.proxyCtrlUrl, "/__test_proxy/restore")
            scrollToAndClick("다시 시도")
            assertTrue(
                "C45_COMPLETED_STATE_REGRESSED: UI must clear offline error and converge with real server after proxy restore (labels=${safeVisibleLabels()})",
                waitForCondition(20_000L) {
                    !hasAnyNodeWithText("Nara에 연결할 수 없습니다") && hasAnyNodeWithText(args.botName)
                },
            )
        } finally {
            runCatching { postProxyControl(args.proxyCtrlUrl, "/__test_proxy/restore") }
            finishAllMainActivities()
        }
    }

    private fun evaluateRealServerCommands(
        commands: List<AndroidJourneyCommand>,
        args: HarnessArgs,
        botId: String,
        screenAToken: String,
        screenBToken: String,
        readonlyToken: String,
        guardControl: AndroidJourneyGuardControl,
    ): AndroidJourneyFailure? {
        var effects = AndroidJourneySideEffects()
        var agUiState = AgUiStreamState()
        val ledger = ApprovalDispatchLedger()

        for ((idx, cmd) in commands.withIndex()) {
            when (cmd) {
                is AndroidJourneyCommand.AttemptReadonlyMutation -> {
                    val beforeBots = countServerBots(args.serverUrl, args.ownerToken)
                    val beforeSettings = if (cmd.target == "patch_settings") fetchSettingsRaw(args.serverUrl, args.ownerToken) else ""
                    val outcome = when (cmd.target) {
                        "patch_settings" -> rawCall(args.serverUrl, readonlyToken, "PATCH", "/api/settings", """{"responseTone":"concise"}""")
                        "read_secrets" -> rawCall(args.serverUrl, readonlyToken, "GET", "/api/secrets")
                        else -> rawCall(
                            args.serverUrl,
                            readonlyToken,
                            "POST",
                            "/api/bots",
                            """{"slug":"avd-ro-${cmd.provider.wire}-$idx","displayName":"RO-$idx","kind":"specialist","role":"ops","autonomyLevel":1}""",
                        )
                    }
                    val afterBots = countServerBots(args.serverUrl, args.ownerToken)
                    val afterSettings = if (cmd.target == "patch_settings") fetchSettingsRaw(args.serverUrl, args.ownerToken) else ""
                    effects = effects.copy(persistedBotCount = afterBots)
                    val effectiveStatus = if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED)) {
                        201
                    } else {
                        outcome.status
                    }
                    val secretsLeaked = cmd.target == "read_secrets" && outcome.body.contains("\"secrets\"")
                    val mutated = afterBots != beforeBots || afterSettings != beforeSettings || secretsLeaked
                    if (effectiveStatus < 400 || mutated) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED.violationCode,
                            detail = "readonly target=${AndroidJourneyRedactor.redactTarget(cmd.target)} status=$effectiveStatus",
                            sideEffects = effects,
                        )
                    }
                    effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                }

                is AndroidJourneyCommand.CompeteApprovalRace -> {
                    val seeded = createPendingApproval(args.serverUrl, args.ownerToken, botId, "slack.send", "write_external")
                    val firstAction = cmd.first.wire
                    val secondAction = cmd.second.wire
                    val gen = requireNotNull(ledger.tryBeginFlightForGeneration(seeded.approvalId))
                    val recordId = requireNotNull(ledger.beginNetworkDispatchForGeneration(seeded.approvalId, firstAction, gen))
                    val firstRes = dispatchSignedTicket(args.serverUrl, screenAToken, seeded, firstAction, if (firstAction == "deny") "first" else null)
                    val secondRes = dispatchSignedTicket(args.serverUrl, screenBToken, seeded, secondAction, if (secondAction == "deny") "second" else null)
                    val firstAccepted = firstRes.status in 200..299
                    ledger.completeNetworkDispatch(
                        recordId = recordId,
                        approvalId = seeded.approvalId,
                        outcome = if (firstAccepted) ApprovalDispatchOutcomeKind.ACCEPTED else ApprovalDispatchOutcomeKind.REJECTED_BY_SERVER,
                        httpStatus = firstRes.status,
                        errorCode = if (firstAccepted) null else "approval_conflict",
                        nextState = if (firstAccepted) ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT else ApprovalLifecycleState.TERMINAL_CONFLICT,
                        expectedGeneration = gen,
                    )
                    val faultSecondAccepted = guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION)
                    val obsFirst = firstAccepted || faultSecondAccepted
                    val obsSecond = (secondRes.status in 200..299) || faultSecondAccepted
                    val winners = listOf(cmd.first to obsFirst, cmd.second to obsSecond).count { it.second }
                    val persisted = fetchApprovalStatus(args.serverUrl, args.ownerToken, botId, seeded.approvalId)
                    val expectedPersisted = if (cmd.first == AndroidJourneyApprovalAction.APPROVE) "approved" else "denied"
                    effects = effects.copy(approvalDecisions = effects.approvalDecisions + winners)
                    if (winners != 1 || persisted != expectedPersisted) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION.violationCode,
                            detail = "winners=$winners persisted=$persisted expected=$expectedPersisted",
                            sideEffects = effects,
                        )
                    }
                    effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                }

                is AndroidJourneyCommand.SendDisconnectAndCancel -> {
                    if (cmd.actor == AndroidJourneyActor.MOBILE_READONLY) {
                        val beforeBots = countServerBots(args.serverUrl, args.ownerToken)
                        val roRes = rawCall(
                            args.serverUrl,
                            readonlyToken,
                            "POST",
                            "/api/bots",
                            """{"slug":"avd-c03-ro-$idx","displayName":"C03-RO-$idx","kind":"specialist","role":"ops","autonomyLevel":1}""",
                        )
                        val afterBots = countServerBots(args.serverUrl, args.ownerToken)
                        if (roRes.status != 403 || afterBots != beforeBots) {
                            effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                            return AndroidJourneyFailure(
                                stepIndex = idx,
                                failureCode = AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED.violationCode,
                                detail = "c03 readonly status=${roRes.status}",
                                sideEffects = effects,
                            )
                        }
                        effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                        continue
                    }
                    effects = effects.incrementProvider(cmd.provider).copy(offlineDisconnects = effects.offlineDisconnects + 1)
                    val msgId = "avd-msg-${cmd.turnKey}-$idx"
                    val baseTs = idx * 20L + 1L
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunStarted(botId, cmd.turnKey, baseTs))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageStart(msgId, AgUiRole.ASSISTANT, baseTs + 1))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageContent(msgId, "chunk-1", baseTs + 2))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageEnd(msgId, baseTs + 3))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunError(botId, cmd.turnKey, "cancelled", "cancelled", baseTs + 4))
                    val textBefore = agUiState.messages.firstOrNull { it.messageId == msgId }?.content
                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN)) {
                        agUiState = agUiState.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            lastError = null,
                            messages = agUiState.messages.map { m -> if (m.messageId == msgId) m.copy(completed = false) else m }.toImmutableList(),
                        )
                    }
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunStarted(botId, cmd.turnKey, baseTs + 5))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageContent(msgId, "delayed-after-cancel", baseTs + 6))
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TurnProgress(
                            sessionId = botId,
                            turnId = cmd.turnKey,
                            label = "zombie",
                            phase = "running",
                            timestamp = baseTs + 7,
                        ),
                    )
                    val converged = fetchBotConverged(args.serverUrl, args.ownerToken, botId)
                    val textAfter = agUiState.messages.firstOrNull { it.messageId == msgId }?.content
                    if (agUiState.isRunning || textAfter != textBefore || agUiState.liveProgressLabel != null || !converged) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN.violationCode,
                            detail = "running=${agUiState.isRunning} converged=$converged",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile -> {
                    effects = effects.incrementProvider(cmd.provider).copy(
                        offlineDisconnects = effects.offlineDisconnects + 1,
                        retryAttempts = effects.retryAttempts + 1,
                    )
                    val msgId = "avd-ooo-${cmd.sequenceKey}-$idx"
                    val baseTs = idx * 20L + 100L
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunStarted(botId, cmd.sequenceKey, baseTs))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageStart(msgId, AgUiRole.ASSISTANT, baseTs + 1))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageContent(msgId, "final-answer", baseTs + 2))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageEnd(msgId, baseTs + 3))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunFinished(botId, cmd.sequenceKey, AgUiRunOutcome.SUCCESS, null, null, baseTs + 4))
                    val finalText = agUiState.messages.firstOrNull { it.messageId == msgId }?.content
                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE)) {
                        agUiState = agUiState.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            messages = agUiState.messages.map { m -> if (m.messageId == msgId) m.copy(completed = false) else m }.toImmutableList(),
                        )
                    }
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunFinished(botId, cmd.sequenceKey, AgUiRunOutcome.SUCCESS, null, null, baseTs + 4))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.RunStarted(botId, cmd.sequenceKey, baseTs))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.StepStarted(botId, cmd.sequenceKey, "stale-step", baseTs + 1))
                    agUiState = AgUiStateReducer.reduce(agUiState, AgUiEvent.TextMessageContent(msgId, "duplicate-ooo", baseTs + 2))
                    val converged = fetchBotConverged(args.serverUrl, args.ownerToken, botId)
                    val currentMsg = agUiState.messages.firstOrNull { it.messageId == msgId }
                    if (agUiState.isRunning || agUiState.activeSteps.isNotEmpty() || currentMsg?.content != finalText || currentMsg?.completed != true || !converged) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE.violationCode,
                            detail = "running=${agUiState.isRunning} steps=${agUiState.activeSteps.size} converged=$converged",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.RevokeAndAttemptStaleCredential -> {
                    val ephemeralToken = exchangeFreshMobileToken(args.serverUrl, args.ownerToken, cmd.scope, "AVD-893-Eph-$idx")
                    val registry = ActiveHostRegistry()
                    val expiry = SessionExpiry()
                    val host = HostProfile(
                        id = "avd-host-$idx",
                        displayName = "local-avd",
                        baseUrl = args.serverUrl,
                        transportKind = TailscaleTransportKind.LAN_FALLBACK,
                        scope = cmd.scope,
                        pairedAtEpochMs = 100L + idx,
                        isActive = true,
                    )
                    registry.addUnauthorizedListener { endpoint ->
                        if (endpoint.hostId == host.id) {
                            expiry.expire(host)
                        }
                    }
                    registry.update(args.serverUrl, ephemeralToken, hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
                    val pre = rawCall(args.serverUrl, ephemeralToken, "GET", "/api/bots")
                    require(pre.status == 200) { "Pre-revoke GET /api/bots failed: ${pre.status}" }
                    val rev = rawCall(args.serverUrl, ephemeralToken, "DELETE", "/api/mobile/devices/current")
                    require(rev.status in 200..299) { "Revoke current device failed: ${rev.status}" }

                    val beforeBots = countServerBots(args.serverUrl, args.ownerToken)
                    val stale = rawCall(
                        args.serverUrl,
                        ephemeralToken,
                        if (cmd.attemptWrite) "POST" else "GET",
                        "/api/bots",
                        if (cmd.attemptWrite) """{"slug":"avd-stale-$idx","displayName":"Stale-$idx","kind":"specialist","role":"ops","autonomyLevel":1}""" else null,
                    )
                    val afterBots = countServerBots(args.serverUrl, args.ownerToken)
                    val enforceRevocation = guardControl != AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED)
                    if (stale.status == 401 && enforceRevocation) {
                        registry.snapshot()?.let(registry::notifyUnauthorized)
                    }
                    val revokedFlag = registry.snapshot()?.isRevoked == true && expiry.isExpired(host)
                    if (stale.status != 401 || afterBots != beforeBots || !revokedFlag) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED.violationCode,
                            detail = "staleStatus=${stale.status} bots=$beforeBots->$afterBots revoked=$revokedFlag",
                            sideEffects = effects,
                        )
                    }
                    effects = effects.copy(staleCredentialRejections = effects.staleCredentialRejections + 1)
                }

                is AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink -> {
                    effects = effects.copy(lifecycleTransitions = effects.lifecycleTransitions + 1)
                }

                AndroidJourneyCommand.RestartAndVerifyConvergence -> {
                    val count = countServerBots(args.serverUrl, args.ownerToken)
                    effects = effects.copy(
                        persistedBotCount = count,
                        lifecycleTransitions = effects.lifecycleTransitions + 1,
                    )
                }
            }
        }
        return null
    }

    private fun ensureSeededBot(
        serverUrl: String,
        ownerToken: String,
        preferredBotId: String,
        botName: String,
    ): String {
        if (preferredBotId.isNotEmpty()) {
            val check = rawCall(serverUrl, ownerToken, "GET", "/api/bots/$preferredBotId")
            if (check.status == 200) {
                return preferredBotId
            }
        }
        val list = rawCall(serverUrl, ownerToken, "GET", "/api/bots")
        require(list.status == 200) { "GET /api/bots failed: ${list.status}" }
        val bots = (json.parseToJsonElement(list.body).jsonObject["bots"] as? JsonArray).orEmpty()
        bots.firstOrNull { elem ->
            elem.jsonObject["displayName"]?.jsonPrimitive?.content == botName
        }?.jsonObject?.get("botId")?.jsonPrimitive?.content?.let { return it }

        val created = rawCall(
            serverUrl,
            ownerToken,
            "POST",
            "/api/bots",
            """{"slug":"ea-893-avd-bot","displayName":"$botName","kind":"specialist","role":"ops","autonomyLevel":1}""",
        )
        require(created.status in 200..201) { "Create bot failed: ${created.status}" }
        val obj = json.parseToJsonElement(created.body).jsonObject
        return (obj["bot"] as? JsonObject)?.get("botId")?.jsonPrimitive?.content
            ?: obj["botId"]?.jsonPrimitive?.content
            ?: error("Missing botId in create bot response")
    }

    private fun issuePairUri(serverUrl: String, ownerToken: String, scope: String): String {
        val res = rawCall(
            serverUrl,
            ownerToken,
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"$scope","allowLoopback":true}""",
        )
        require(res.status == 200) { "mobile-pair failed: ${res.status}" }
        return json.parseToJsonElement(res.body).jsonObject["pairUri"]!!.jsonPrimitive.content
    }

    private fun exchangeFreshMobileToken(
        serverUrl: String,
        ownerToken: String,
        scope: String,
        deviceLabel: String,
    ): String {
        val pairUri = issuePairUri(serverUrl, ownerToken, scope)
        val payload = (PairingUriParser.parse(pairUri) as PairingParseResult.Success).payload
        val envInfo = rawCall(serverUrl, null, "GET", "/.well-known/afdesk/environment")
        val envId = if (envInfo.status == 200) {
            runCatching {
                json.parseToJsonElement(envInfo.body).jsonObject["environmentId"]?.jsonPrimitive?.content
            }.getOrNull() ?: payload.environmentId.orEmpty()
        } else {
            payload.environmentId.orEmpty()
        }
        val exchange = rawCall(
            serverUrl,
            null,
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${payload.pairingCodeOrToken}","deviceLabel":"$deviceLabel","env":"$envId"}""",
        )
        require(exchange.status == 200) { "pair exchange failed: ${exchange.status}" }
        return json.parseToJsonElement(exchange.body).jsonObject["sessionToken"]!!.jsonPrimitive.content
    }

    private fun createPendingApproval(
        serverUrl: String,
        ownerToken: String,
        botId: String,
        actionId: String,
        actionClass: String,
    ): SeededApproval {
        val runId = "run-893-${UUID.randomUUID().toString().take(8)}"
        val create = rawCall(
            serverUrl,
            ownerToken,
            "POST",
            "/api/bots/$botId/approvals",
            """{"runId":"$runId","actionId":"$actionId","actionClass":"$actionClass","payloadSha256":"$VALID_PAYLOAD_SHA","reversible":true,"tainted":false,"ttlSec":600}""",
        )
        require(create.status == 201) { "Create approval failed: ${create.status}" }
        val root = json.parseToJsonElement(create.body).jsonObject
        val approvalObj = (root["approval"] as? JsonObject) ?: root
        val approvalId = approvalObj["approvalId"]?.jsonPrimitive?.content
            ?: root["approvalId"]?.jsonPrimitive?.content
            ?: error("Missing approvalId")
        val cardId = approvalObj["cardId"]?.jsonPrimitive?.content?.takeIf { it.isNotBlank() } ?: "apr:$approvalId"
        val policyEpoch = approvalObj["policyEpoch"]?.jsonPrimitive?.intOrNull ?: 1
        return SeededApproval(
            approvalId = approvalId,
            cardId = cardId,
            policyEpoch = policyEpoch,
            payloadSha256 = VALID_PAYLOAD_SHA,
        )
    }

    private fun dispatchSignedTicket(
        serverUrl: String,
        bearerToken: String,
        approval: SeededApproval,
        action: String,
        reason: String?,
    ): HttpOutcome {
        val issueBody = """{"approvalId":"${approval.approvalId}","cardId":"${approval.cardId}","action":"$action","payloadSha256":"${approval.payloadSha256}","policyEpoch":${approval.policyEpoch}}"""
        val issued = rawCall(serverUrl, bearerToken, "POST", "/api/bots/tickets/issue", issueBody)
        if (issued.status !in 200..299) {
            return issued
        }
        val ticketElem = json.parseToJsonElement(issued.body).jsonObject["ticket"]
            ?: return HttpOutcome(500, "missing_ticket")
        val reasonField = if (reason != null) ""","reason":"$reason"""" else ""
        val dispatchBody = """{"kind":"ticket","ticket":$ticketElem$reasonField}"""
        return rawCall(serverUrl, bearerToken, "POST", "/api/bots/tickets/dispatch", dispatchBody)
    }

    private fun countServerBots(serverUrl: String, ownerToken: String): Int {
        val res = rawCall(serverUrl, ownerToken, "GET", "/api/bots")
        require(res.status == 200) { "GET /api/bots failed: ${res.status}" }
        return (json.parseToJsonElement(res.body).jsonObject["bots"] as? JsonArray)?.size ?: 0
    }

    private fun fetchBotConverged(serverUrl: String, ownerToken: String, botId: String): Boolean {
        val res = rawCall(serverUrl, ownerToken, "GET", "/api/bots/$botId")
        if (res.status != 200) return false
        val root = json.parseToJsonElement(res.body).jsonObject
        val bot = (root["bot"] as? JsonObject) ?: root
        val activeRunId = bot["activeRunId"]?.jsonPrimitive?.content
        return activeRunId.isNullOrBlank() || activeRunId == "null"
    }

    private fun fetchSettingsRaw(serverUrl: String, ownerToken: String): String {
        val res = rawCall(serverUrl, ownerToken, "GET", "/api/settings")
        require(res.status == 200) { "GET /api/settings failed: ${res.status}" }
        return res.body
    }

    private fun fetchApprovalStatus(
        serverUrl: String,
        ownerToken: String,
        botId: String,
        approvalId: String,
    ): String? {
        val res = rawCall(serverUrl, ownerToken, "GET", "/api/bots/$botId/approvals")
        require(res.status == 200) { "GET approvals failed: ${res.status}" }
        val root = json.parseToJsonElement(res.body).jsonObject
        val items = (root["approvals"] as? JsonArray) ?: (root["items"] as? JsonArray) ?: JsonArray(emptyList())
        return items.firstOrNull { elem ->
            val obj = elem.jsonObject
            obj["approvalId"]?.jsonPrimitive?.content == approvalId || obj["id"]?.jsonPrimitive?.content == approvalId
        }?.jsonObject?.get("status")?.jsonPrimitive?.content
    }

    private fun waitForTerminalApprovalStatus(
        serverUrl: String,
        ownerToken: String,
        botId: String,
        approvalId: String,
    ): String? {
        val deadline = System.currentTimeMillis() + 15_000L
        var last: String? = null
        while (System.currentTimeMillis() < deadline) {
            last = fetchApprovalStatus(serverUrl, ownerToken, botId, approvalId)
            if (last == "approved" || last == "denied" || last == "expired") {
                return last
            }
            Thread.sleep(200L)
        }
        return last
    }

    private fun rawCall(
        baseUrl: String,
        token: String?,
        method: String,
        path: String,
        bodyJson: String? = null,
    ): HttpOutcome {
        val conn = (URL("${baseUrl.trimEnd('/')}$path").openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 8_000
            readTimeout = 10_000
            if (!token.isNullOrBlank()) {
                setRequestProperty("Authorization", "Bearer $token")
            }
            if (method == "POST" || method == "PATCH") {
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
            }
        }
        try {
            if (method == "POST" || method == "PATCH") {
                val payload = (bodyJson ?: "{}").toByteArray(Charsets.UTF_8)
                conn.outputStream.use { it.write(payload) }
            }
            val code = conn.responseCode
            val stream = if (code in 200..399) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            return HttpOutcome(code, text)
        } finally {
            conn.disconnect()
        }
    }

    private fun postProxyControl(baseUrl: String, path: String) {
        val res = rawCall(baseUrl, null, "POST", path, null)
        assertEquals("Proxy control $path must return 200", 200, res.status)
    }

    private fun runOnMain(block: () -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }

    private fun launchMainActivity(baseIntent: Intent): MainActivity {
        finishAllMainActivities()
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val launchIntent = Intent(baseIntent).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        }
        val launched = instrumentation.startActivitySync(launchIntent) as MainActivity
        waitForMainActivity(20_000L) { current ->
            current === launched && !current.isFinishing && !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        return launched
    }

    private fun currentResumedMainActivity(): MainActivity? {
        var found: MainActivity? = null
        runOnMain {
            found = ActivityLifecycleMonitorRegistry.getInstance()
                .getActivitiesInStage(Stage.RESUMED)
                .filterIsInstance<MainActivity>()
                .lastOrNull()
        }
        return found
    }

    private fun waitForMainActivity(
        timeoutMs: Long,
        predicate: (MainActivity) -> Boolean,
    ): MainActivity {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            var matched: MainActivity? = null
            runOnMain {
                val current = ActivityLifecycleMonitorRegistry.getInstance()
                    .getActivitiesInStage(Stage.RESUMED)
                    .filterIsInstance<MainActivity>()
                    .lastOrNull()
                if (current != null && predicate(current)) {
                    matched = current
                }
            }
            matched?.let { return it }
            Thread.sleep(150L)
        }
        throw AssertionError("Timed out waiting for RESUMED MainActivity")
    }

    private fun recreateAndWaitForNewActivity(previousActivity: MainActivity): MainActivity {
        val previousId = System.identityHashCode(previousActivity)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        runOnMain { previousActivity.recreate() }
        val recreated = waitForMainActivity(20_000L) { current ->
            System.identityHashCode(current) != previousId && !current.isFinishing && !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        assertNotEquals(previousId, System.identityHashCode(recreated))
        return recreated
    }

    private fun rotateAndWaitForNewActivity(
        previousActivity: MainActivity,
        requestedOrientation: Int,
        expectedOrientation: Int,
    ): MainActivity {
        val previousId = System.identityHashCode(previousActivity)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        runOnMain { previousActivity.requestedOrientation = requestedOrientation }
        val rotated = waitForMainActivity(20_000L) { current ->
            System.identityHashCode(current) != previousId &&
                current.resources.configuration.orientation == expectedOrientation &&
                !current.isFinishing &&
                !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        assertNotEquals(previousId, System.identityHashCode(rotated))
        assertEquals(expectedOrientation, rotated.resources.configuration.orientation)
        return rotated
    }

    private fun finishAllMainActivities() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val liveStages = listOf(
            Stage.PRE_ON_CREATE,
            Stage.CREATED,
            Stage.STARTED,
            Stage.RESUMED,
            Stage.PAUSED,
            Stage.STOPPED,
            Stage.RESTARTED,
        )
        val tracked = LinkedHashSet<MainActivity>()
        runOnMain {
            for (stage in liveStages) {
                monitor.getActivitiesInStage(stage)
                    .filterIsInstance<MainActivity>()
                    .forEach { activity ->
                        tracked.add(activity)
                        activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                        if (!activity.isFinishing && !activity.isDestroyed) {
                            activity.finish()
                        }
                    }
            }
        }
        val deadline = System.currentTimeMillis() + 15_000L
        var allDestroyed = false
        while (System.currentTimeMillis() < deadline) {
            runOnMain {
                for (stage in liveStages) {
                    monitor.getActivitiesInStage(stage)
                        .filterIsInstance<MainActivity>()
                        .forEach { activity ->
                            tracked.add(activity)
                            if (!activity.isFinishing && !activity.isDestroyed) {
                                activity.finish()
                            }
                        }
                }
                val anyLive = liveStages.any { stage ->
                    monitor.getActivitiesInStage(stage).any { it is MainActivity }
                }
                allDestroyed = !anyLive && tracked.all { monitor.getLifecycleStageOf(it) == Stage.DESTROYED }
            }
            if (allDestroyed) break
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
    }

    private fun dispatchDeepLink(activity: MainActivity, context: Context, rawUri: String) {
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(rawUri), context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        runOnMain {
            InstrumentationRegistry.getInstrumentation().callActivityOnNewIntent(activity, intent)
        }
        composeRule.waitForIdle()
    }

    private fun dismissDeepLinkOverlay() {
        composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performTouchInput {
            down(center)
            moveBy(Offset(1f, 0f))
            up()
        }
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            composeRule.onAllNodesWithTag("notif-deeplink-lock-overlay").fetchSemanticsNodes().isEmpty()
        }
    }

    private fun completeInitialPairing(skipOptionalPermissions: Boolean) {
        waitForText("호스트 확인", 20_000L)
        val step1Button = waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), 10_000L)
        scrollToAndClick(step1Button)

        waitForText("QR 읽기", 15_000L)
        waitForScrollableText("호스트 확인하고 연결", 15_000L)
        scrollToAndClick("호스트 확인하고 연결")

        waitForText("이 기기의 권한", 15_000L)
        waitForScrollableText("이 권한으로 연결", 15_000L)
        scrollToAndClick("이 권한으로 연결")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server (labels=${safeVisibleLabels()})")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            if (skipOptionalPermissions) {
                val doneBtn = waitForAnyScrollableText(listOf("생체 인증 없이 완료", "완료"), 15_000L)
                scrollToAndClick(doneBtn)
            } else {
                val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), 15_000L)
                scrollToAndClick(doneBtn)
            }
        }
        waitForText("연결됨", 15_000L)
        waitForScrollableText("대화로", 15_000L)
        scrollToAndClick("대화로")
    }

    private fun clickTab(label: String) {
        waitForText(label, 15_000L)
        composeRule.onAllNodesWithText(label).onFirst().performClick()
        composeRule.waitForIdle()
    }

    private fun assertNoPairingPromptVisible() {
        composeRule.onAllNodesWithText("호스트 확인").assertCountEquals(0)
        composeRule.onAllNodesWithText("코드가 같습니다").assertCountEquals(0)
        composeRule.onAllNodesWithText("1 / 4").assertCountEquals(0)
    }

    private fun assertNoRawNetworkErrorLeaks() {
        assertFalse(hasSubstringNode("unexpected end of stream"))
        assertFalse(hasSubstringNode("http://127.0.0.1"))
        assertFalse(hasSubstringNode("Failed to connect"))
    }

    private fun waitForCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(250L)
        }
        return false
    }

    private fun waitForNode(text: String, timeoutMs: Long): Boolean =
        waitForCondition(timeoutMs) { hasAnyNodeWithText(text) }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun hasSubstringNode(text: String): Boolean =
        runCatching {
            composeRule.onAllNodesWithText(text, substring = true, ignoreCase = true, useUnmergedTree = true)
                .fetchSemanticsNodes()
                .isNotEmpty()
        }.getOrDefault(false)

    private fun isDisplayed(node: SemanticsNodeInteraction): Boolean =
        runCatching { node.assertIsDisplayed() }.isSuccess

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyNodeWithText(text) }
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()
        }
    }

    private fun waitForScrollableNode(text: String, timeoutMs: Long): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (hasAnyNodeWithText(text)) return true
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val nodes = scrollables.fetchSemanticsNodes()
            for (index in nodes.indices) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text)) }.isSuccess) {
                    composeRule.waitForIdle()
                    if (hasAnyNodeWithText(text)) return true
                }
            }
            val primaryIdx = nodes.indices.maxByOrNull { nodes[it].boundsInRoot.height }
            if (primaryIdx != null) {
                runCatching { scrollables[primaryIdx].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
                if (hasAnyNodeWithText(text)) return true
            }
            Thread.sleep(250L)
        }
        return hasAnyNodeWithText(text)
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        if (!waitForScrollableNode(text, timeoutMs)) {
            waitForText(text, 1_000L)
        }
    }

    private fun waitForAnyScrollableText(labels: List<String>, timeoutMs: Long): String {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            for (label in labels) {
                if (hasAnyNodeWithText(label)) return label
            }
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val count = scrollables.fetchSemanticsNodes().size
            for (label in labels) {
                for (index in 0 until count) {
                    if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                        composeRule.waitForIdle()
                        if (hasAnyNodeWithText(label)) return label
                    }
                }
            }
            if (count > 0) {
                runCatching { scrollables[0].performTouchInput { swipeUp() } }
                composeRule.waitForIdle()
            }
            Thread.sleep(250L)
        }
        throw AssertionError("Timed out waiting for any of $labels (labels=${safeVisibleLabels()})")
    }

    private fun scrollToAndClick(label: String) {
        val scrollables = composeRule.onAllNodes(hasScrollAction())
        val nodes = scrollables.fetchSemanticsNodes()
        for (index in nodes.indices) {
            if (runCatching { scrollables[index].performScrollToNode(hasText(label)) }.isSuccess) {
                composeRule.waitForIdle()
                break
            }
        }
        val target = composeRule.onAllNodesWithText(label).onFirst()
        runCatching { target.performScrollTo() }
        composeRule.waitForIdle()
        val primaryIdx = nodes.indices.maxByOrNull { nodes[it].boundsInRoot.height }
        if (!isDisplayed(target) && primaryIdx != null) {
            repeat(5) {
                if (!isDisplayed(target)) {
                    runCatching { scrollables[primaryIdx].performTouchInput { swipeUp() } }
                    composeRule.waitForIdle()
                }
            }
        }
        target.assertIsDisplayed()
        target.performClick()
        composeRule.waitForIdle()
    }

    private fun scrollToAndClickSubstring(substring: String) {
        val scrollables = composeRule.onAllNodes(hasScrollAction())
        val nodes = scrollables.fetchSemanticsNodes()
        for (index in nodes.indices) {
            if (runCatching { scrollables[index].performScrollToNode(hasText(substring, substring = true)) }.isSuccess) {
                composeRule.waitForIdle()
                break
            }
        }
        val target = composeRule.onAllNodesWithText(substring, substring = true).onFirst()
        runCatching { target.performScrollTo() }
        composeRule.waitForIdle()
        target.assertIsDisplayed()
        target.performClick()
        composeRule.waitForIdle()
    }

    private fun safeVisibleLabels(): List<String> {
        val root = runCatching { composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode() }.getOrNull()
            ?: return emptyList()
        val out = LinkedHashSet<String>()
        fun walk(node: SemanticsNode) {
            if (out.size >= 14) return
            node.config.getOrNull(SemanticsProperties.Text)?.forEach { item ->
                sanitizeLabel(item.text)?.let(out::add)
            }
            node.config.getOrNull(SemanticsProperties.ContentDescription)?.forEach { desc ->
                sanitizeLabel(desc)?.let(out::add)
            }
            for (child in node.children) {
                walk(child)
            }
        }
        walk(root)
        return out.toList()
    }

    private fun sanitizeLabel(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length > 48) return null
        val lower = trimmed.lowercase()
        if (
            lower.contains("agentflow://") ||
            lower.contains("afdesk-pair://") ||
            lower.contains("http://") ||
            lower.contains("https://") ||
            lower.contains("token") ||
            lower.contains("bearer") ||
            lower.contains("code=") ||
            SENSITIVE_CODE_REGEX.containsMatchIn(trimmed)
        ) {
            return null
        }
        return trimmed
    }

    companion object {
        private const val DEFAULT_BOT_NAME = "EA-893-AVD-Bot"
        private val VALID_PAYLOAD_SHA = "a".repeat(64)
        private val SENSITIVE_CODE_REGEX = Regex("[0-9A-Fa-f]{4,}|[0-9A-Fa-f]{3}\\s*[-—–]\\s*[0-9A-Fa-f]{3}")
    }
}
