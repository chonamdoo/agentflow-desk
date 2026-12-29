package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ApplicationProvider
import androidx.test.espresso.Espresso
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.model.MobileScope
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.UUID
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class BotDod894RealServerE2eTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

    private data class ServerArgs(
        val serverUrl: String,
        val ownerToken: String,
    )

    private data class HttpOutcome(
        val status: Int,
        val body: String,
    )

    private fun readServerArgs(): ServerArgs {
        val args = InstrumentationRegistry.getArguments()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val ownerToken = args.getString("afdesk_owner_token")?.trim().orEmpty()
        require(serverUrl.isNotEmpty() && ownerToken.isNotEmpty()) {
            "Missing real-server instrumentation args ('afdesk_server_url', 'afdesk_owner_token')"
        }
        require(Uri.parse(serverUrl).host == "127.0.0.1") {
            "Expected loopback real server URL, got $serverUrl"
        }
        return ServerArgs(serverUrl = serverUrl, ownerToken = ownerToken)
    }

    @Test
    fun usageModalAndBotSwitchPreventDuplicateExecutionAgainstRealServer() {
        val args = readServerArgs()
        val nonce = UUID.randomUUID().toString().take(8)
        val botAName = "사용량봇A $nonce"
        val botBName = "전환봇B $nonce"
        val botAId = createBot(args, botAName)
        val botBId = createBot(args, botBName)

        val usageResponse = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/usage/sessions/bot:$botAId")
        assertEquals("Session usage endpoint must return 200", 200, usageResponse.status)
        val usageContext = json.parseToJsonElement(usageResponse.body).jsonObject["contextUsage"]?.jsonObject
        val expectedModel = usageContext?.get("model")?.jsonPrimitive?.contentOrNull?.takeIf { it.isNotBlank() } ?: "미확인"
        val expectedOwnerRaw = usageContext?.get("compaction")?.jsonObject?.get("owner")?.jsonPrimitive?.contentOrNull
        assertEquals("desk", expectedOwnerRaw)

        val pairUri = issuePairUri(args, MobileScope.MOBILE_STANDARD.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing()
            openBotFromHome(botAName)

            waitForTag("composer-plus-button", 15_000L)
            composeRule.onNodeWithTag("composer-plus-button").assertIsDisplayed().performClick()
            waitForTag("composer-usage", 15_000L)
            composeRule.onNodeWithTag("composer-usage").assertIsDisplayed().performClick()

            waitForText("모델  $expectedModel", 15_000L)
            composeRule.onNodeWithText("모델  $expectedModel").assertIsDisplayed()
            composeRule.onNodeWithText("조기 압축 주체  Nara 직접 관리").assertIsDisplayed()
            composeRule.onNodeWithText("사용한 토큰", substring = true).assertIsDisplayed()

            Espresso.pressBack()
            composeRule.waitForIdle()
            if (hasAnyNodeWithText("입력 도구")) {
                Espresso.pressBack()
                composeRule.waitForIdle()
            }

            val sentText = "단일 전송 확인 $nonce"
            val otherDraft = "다른 봇 초안 $nonce"
            waitForTag("composer-input", 15_000L)
            composeRule.onNodeWithTag("composer-input").assertIsEnabled().performTextInput(sentText)
            composeRule.onNodeWithContentDescription("보내기").assertIsEnabled().performClick()

            navigateBackToBotList(botBName)
            scrollToAndClick(botBName)
            waitForTag("composer-input", 15_000L)
            composeRule.onNodeWithTag("composer-input").assertIsEnabled().performTextInput(otherDraft)

            val persisted = waitForCondition(20_000L) {
                countUserMessagesMatching(args, botAId, sentText) >= 1
            }
            assertTrue("Sent message must persist on real server for botA", persisted)
            composeRule.onNodeWithText(otherDraft).assertIsDisplayed()

            navigateBackToBotList(botAName)
            scrollToAndClick(botAName)
            waitForTag("composer-input", 15_000L)

            val restoredEditable = editableTextOfTag("composer-input")
            assertEquals("Delivered message must not resurrect as draft after bot switch", "", restoredEditable)
            composeRule.waitUntil(timeoutMillis = 15_000L) {
                composeRule.onAllNodesWithContentDescription("보내기, 입력 필요").fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.onNodeWithContentDescription("보내기, 입력 필요").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onNodeWithContentDescription("보내기, 입력 필요").performTouchInput { click() }
            composeRule.waitForIdle()
            assertEquals(
                "Bot switch must execute sent message exactly once on real server",
                1,
                countUserMessagesMatching(args, botAId, sentText),
            )
            assertEquals(
                "Draft on botB must not be sent automatically",
                0,
                countUserMessagesMatching(args, botBId, otherDraft),
            )
        }
    }

    @Test
    fun readOnlyScopeLocksComposerVoiceAndGenUiFormsWithReasonAgainstRealServer() {
        val args = readServerArgs()
        val nonce = UUID.randomUUID().toString().take(8)
        val botName = "보기전용봇 $nonce"
        val botId = createBot(args, botName)
        val inlineBlockId = "blk-inline-$nonce"
        val sheetBlockId = "blk-sheet-$nonce"
        val inlineTitle = "인라인 폼 $nonce"
        val sheetTitle = "상세 시트 폼 $nonce"

        createGenUiForm(
            args = args,
            botId = botId,
            blockId = inlineBlockId,
            title = inlineTitle,
            submitLabel = "제출",
            fieldsJson = """[{"id":"target","label":"대상","required":true,"value":"staging"}]""",
        )
        createGenUiForm(
            args = args,
            botId = botId,
            blockId = sheetBlockId,
            title = sheetTitle,
            submitLabel = "시트 제출",
            fieldsJson = """[
                {"id":"f1","label":"항목 1","required":true,"value":"값 1"},
                {"id":"f2","label":"항목 2","required":true,"value":"값 2"},
                {"id":"f3","label":"항목 3","required":true,"value":"값 3"},
                {"id":"f4","label":"항목 4","required":true,"value":"값 4"}
            ]""".trimIndent(),
        )

        val pairUri = issuePairUri(args, MobileScope.MOBILE_READONLY.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing()
            openBotFromHome(botName)

            val readOnlyNotice = "보기만 권한에서는 메시지를 보낼 수 없습니다."
            waitForText(readOnlyNotice, 20_000L)
            composeRule.onNodeWithTag("composer-input").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onNodeWithContentDescription("보내기").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onNodeWithContentDescription("딥 드릴").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onNode(hasContentDescription("모델 선택", substring = true)).assertIsDisplayed().assertIsNotEnabled()

            composeRule.onNodeWithContentDescription("보내기").performTouchInput { click() }
            composeRule.onNodeWithContentDescription("딥 드릴").performTouchInput { click() }
            composeRule.onNode(hasContentDescription("모델 선택", substring = true)).performTouchInput { click() }
            composeRule.waitForIdle()

            composeRule.onNodeWithTag("composer-plus-button").assertIsDisplayed().performClick()
            waitForText("파일 추가", 10_000L)
            composeRule.onNodeWithText("파일 추가").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onNodeWithTag("composer-voice-mic").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onNodeWithTag("composer-voice-mic").performTouchInput { click() }
            composeRule.waitForIdle()
            composeRule.onAllNodesWithText("듣고 있어요…").assertCountEquals(0)
            composeRule.onAllNodesWithTag("composer-voice-cancel").assertCountEquals(0)
            composeRule.onAllNodesWithTag("composer-voice-send").assertCountEquals(0)
            composeRule.onAllNodesWithTag("composer-voice-banner").assertCountEquals(0)
            Espresso.pressBack()
            composeRule.waitForIdle()

            waitForText("제출", 15_000L)
            composeRule.onNodeWithText("제출").assertIsDisplayed().assertIsNotEnabled()
            composeRule.onAllNodesWithTag("genui-lock-notice").onFirst().assertIsDisplayed()
            composeRule.onNodeWithText("제출").performTouchInput { click() }
            composeRule.waitForIdle()

            waitForScrollableText(sheetTitle, 15_000L)
            scrollToAndClick(sheetTitle)
            waitForText("시트 제출", 15_000L)
            composeRule.onNodeWithText("시트 제출").assertIsDisplayed().assertIsNotEnabled()
            assertTrue(
                "Sheet form must display lock notice in read-only mode",
                composeRule.onAllNodesWithTag("genui-lock-notice").fetchSemanticsNodes().isNotEmpty(),
            )
            composeRule.onNodeWithText("시트 제출").performTouchInput { click() }
            composeRule.waitForIdle()
            Espresso.pressBack()
            composeRule.waitForIdle()

            assertEquals("Read-only bot thread must record 0 user messages", 0, countAllUserMessages(args, botId))
            assertEquals("Inline GenUI form must remain open", "open", genUiBlockStatus(args, botId, inlineBlockId))
            assertEquals("Sheet GenUI form must remain open", "open", genUiBlockStatus(args, botId, sheetBlockId))
        }
    }

    @Test
    fun revokedDeviceBotThreadShowsExpiredReasonAndReconnectWithoutComposerAgainstRealServer() {
        val args = readServerArgs()
        val nonce = UUID.randomUUID().toString().take(8)
        val botName = "해지확인봇 $nonce"
        val botId = createBot(args, botName)
        val pairUri = issuePairUri(args, MobileScope.MOBILE_STANDARD.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing()
            openBotFromHome(botName)

            waitForTag("composer-input", 15_000L)
            composeRule.onNodeWithTag("composer-input").assertIsDisplayed().assertIsEnabled()

            val draft = "해지 전 초안 $nonce"
            composeRule.onNodeWithTag("composer-input").performTextInput(draft)
            Espresso.closeSoftKeyboard()
            composeRule.waitForIdle()
            assertEquals(draft, editableTextOfTag("composer-input"))
            val sendPosition = composeRule.onNodeWithContentDescription("보내기")
                .assertIsDisplayed().assertIsEnabled().fetchSemanticsNode().boundsInRoot.center

            val revokeOutcome = rawCall(args.serverUrl, args.ownerToken, "DELETE", "/api/network/devices")
            assertEquals("Revoking paired device on real server must succeed", 200, revokeOutcome.status)
            composeRule.onRoot().performTouchInput { click(sendPosition) }

            waitForText(NaraReconnectionCopy.COMPOSER_CLEARED, 25_000L)
            composeRule.onNodeWithText(NaraReconnectionCopy.COMPOSER_CLEARED).assertIsDisplayed()
            composeRule.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).assertIsDisplayed()
            composeRule.onAllNodes(hasSetTextAction()).assertCountEquals(0)

            composeRule.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
            waitForText("기기 연결", 15_000L)
            composeRule.onNodeWithText("기기 연결").assertIsDisplayed()

            assertEquals(
                "Revoked device must record 0 bot messages on real server",
                0,
                countAllUserMessages(args, botId),
            )
        }
    }

    @Test
    fun conversationStopLeavesBotUnpausedAndReadonlyReturns403AgainstRealServer() {
        val args = readServerArgs()
        val nonce = UUID.randomUUID().toString().take(8)
        val botAName = "중지확인봇A $nonce"
        val botBName = "유지확인봇B $nonce"
        val botAId = createBot(args, botAName)
        val botBId = createBot(args, botBName)

        val hostStatus = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/host/status")
        assertEquals("Host status endpoint must return 200", 200, hostStatus.status)
        val hostStatusObj = json.parseToJsonElement(hostStatus.body).jsonObject
        assertTrue(
            "Real server currently omits desktopConnected so client stays fail-closed UNKNOWN",
            "desktopConnected" !in hostStatusObj,
        )

        val sendOutcome = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/bots/$botAId/messages",
            """{"prompt":"중지 경로 검증 $nonce","content":"중지 경로 검증 $nonce"}""",
        )
        assertTrue("Create bot conversation message must succeed: ${sendOutcome.status}", sendOutcome.status in 200..201)
        val convId = json.parseToJsonElement(sendOutcome.body).jsonObject
            .getValue("conversationId").jsonPrimitive.content

        val stopOutcome = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/bots/$botAId/conversations/$convId/stop",
            "{}",
        )
        assertEquals("Conversation stop must return 200", 200, stopOutcome.status)
        val stopBody = json.parseToJsonElement(stopOutcome.body).jsonObject
        assertEquals("true", stopBody["ok"]?.jsonPrimitive?.contentOrNull)
        assertEquals(botAId, stopBody["botId"]?.jsonPrimitive?.contentOrNull)
        assertEquals(convId, stopBody["conversationId"]?.jsonPrimitive?.contentOrNull)

        assertEquals("Conversation stop must not pause botA", false, isBotPaused(args, botAId))
        assertEquals("Conversation stop must not pause sibling botB", false, isBotPaused(args, botBId))

        val readonlyToken = exchangePairSessionToken(args, MobileScope.MOBILE_READONLY.wire)
        val readonlyStop = rawCall(
            args.serverUrl,
            readonlyToken,
            "POST",
            "/api/bots/$botAId/conversations/$convId/stop",
            "{}",
        )
        assertEquals("Read-only token must receive 403 on conversation stop", 403, readonlyStop.status)

        val pairUri = issuePairUri(args, MobileScope.MOBILE_STANDARD.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing()
            composeRule.onAllNodesWithText("데스크톱만 끊겼습니다").assertCountEquals(0)
            openBotFromHome(botAName)
            waitForTag("composer-input", 15_000L)
            composeRule.onNodeWithTag("composer-input").assertIsDisplayed().assertIsEnabled()
        }
    }

    private fun isBotPaused(args: ServerArgs, botId: String): Boolean {
        val response = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/bots/$botId")
        assertEquals(200, response.status)
        val root = json.parseToJsonElement(response.body).jsonObject
        val bot = (root["bot"] as? JsonObject) ?: root
        val state = bot["state"]?.jsonPrimitive?.contentOrNull
        val paused = bot["paused"]?.jsonPrimitive?.contentOrNull == "true"
        return paused || state == "paused"
    }

    private fun exchangePairSessionToken(args: ServerArgs, scope: String): String {
        val pairResponse = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/network/mobile-pair",
            """{"allowLoopback":true,"scope":"$scope"}""",
        )
        require(pairResponse.status in 200..201) { "Pair code issue failed: ${pairResponse.status}" }
        val pairRoot = json.parseToJsonElement(pairResponse.body).jsonObject
        val code = pairRoot.getValue("code").jsonPrimitive.content
        val envInfo = rawCall(args.serverUrl, null, "GET", "/.well-known/afdesk/environment")
        val envId = if (envInfo.status == 200) {
            runCatching {
                json.parseToJsonElement(envInfo.body).jsonObject["environmentId"]?.jsonPrimitive?.contentOrNull
            }.getOrNull()
        } else {
            null
        } ?: pairRoot["environmentId"]?.jsonPrimitive?.contentOrNull
            ?: pairRoot["envId"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val exchange = rawCall(
            args.serverUrl,
            null,
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"$code","deviceLabel":"readonly-stop-check","env":"$envId"}""",
        )
        require(exchange.status == 200) { "Pair exchange failed: ${exchange.status} ${exchange.body}" }
        return json.parseToJsonElement(exchange.body).jsonObject.getValue("sessionToken").jsonPrimitive.content
    }

    private fun createBot(args: ServerArgs, displayName: String): String {
        val response = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/bots",
            """{"displayName":"$displayName","kind":"assistant","role":"verifier","autonomyLevel":1}""",
        )
        require(response.status in 200..201) { "Create bot failed: ${response.status} ${response.body}" }
        val root = json.parseToJsonElement(response.body).jsonObject
        return ((root["bot"] as? JsonObject) ?: root).getValue("botId").jsonPrimitive.content
    }

    private fun createGenUiForm(
        args: ServerArgs,
        botId: String,
        blockId: String,
        title: String,
        submitLabel: String,
        fieldsJson: String,
    ) {
        val response = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/bots/$botId/genui",
            """{"blockId":"$blockId","kind":"form","title":"$title","submitLabel":"$submitLabel","fields":$fieldsJson}""",
        )
        require(response.status in 200..201) { "Create GenUI form failed: ${response.status} ${response.body}" }
    }

    private fun genUiBlockStatus(args: ServerArgs, botId: String, blockId: String): String {
        val response = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/bots/$botId/genui")
        assertEquals(200, response.status)
        val blocks = json.parseToJsonElement(response.body).jsonObject["blocks"] as? JsonArray ?: JsonArray(emptyList())
        return blocks
            .map { it.jsonObject }
            .first { it["blockId"]?.jsonPrimitive?.contentOrNull == blockId }
            .getValue("status")
            .jsonPrimitive
            .content
    }

    private fun countUserMessagesMatching(args: ServerArgs, botId: String, expectedText: String): Int {
        val response = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/bots/$botId/messages")
        assertEquals(200, response.status)
        val messages = json.parseToJsonElement(response.body).jsonObject["messages"] as? JsonArray ?: JsonArray(emptyList())
        return messages.count { element ->
            val obj = element.jsonObject
            obj["role"]?.jsonPrimitive?.contentOrNull == "user" &&
                obj["content"]?.jsonPrimitive?.contentOrNull?.contains(expectedText) == true
        }
    }

    private fun countAllUserMessages(args: ServerArgs, botId: String): Int {
        val response = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/bots/$botId/messages")
        assertEquals(200, response.status)
        val messages = json.parseToJsonElement(response.body).jsonObject["messages"] as? JsonArray ?: JsonArray(emptyList())
        return messages.count { it.jsonObject["role"]?.jsonPrimitive?.contentOrNull == "user" }
    }

    private fun issuePairUri(args: ServerArgs, scope: String): String {
        val response = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/network/mobile-pair",
            """{"allowLoopback":true,"scope":"$scope"}""",
        )
        require(response.status in 200..201) { "Issue pair URI failed: ${response.status} ${response.body}" }
        val root = json.parseToJsonElement(response.body).jsonObject
        val code = root.getValue("code").jsonPrimitive.content
        val envId = root["environmentId"]?.jsonPrimitive?.contentOrNull
            ?: root["envId"]?.jsonPrimitive?.contentOrNull
        val encodedHost = URLEncoder.encode(args.serverUrl, "UTF-8")
        val encodedCode = URLEncoder.encode(code, "UTF-8")
        val encodedScope = URLEncoder.encode(scope, "UTF-8")
        val envQuery = if (!envId.isNullOrBlank()) "&env=${URLEncoder.encode(envId, "UTF-8")}" else ""
        return "agentflow://pair?host=$encodedHost&code=$encodedCode&scope=$encodedScope$envQuery"
    }

    private fun rawCall(
        baseUrl: String,
        token: String?,
        method: String,
        path: String,
        bodyJson: String? = null,
    ): HttpOutcome {
        val conn = (URL("$baseUrl$path").openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 10_000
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

    private fun completeInitialPairing() {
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
            val doneBtn = waitForAnyScrollableText(listOf("생체 인증 없이 완료", "완료"), 15_000L)
            scrollToAndClick(doneBtn)
        }
        waitForText("연결됨", 15_000L)
        waitForScrollableText("대화로", 15_000L)
        scrollToAndClick("대화로")
    }

    private fun openBotFromHome(botName: String) {
        composeRule.openBotsFromDrawer()
        waitForScrollableText(botName, 20_000L)
        scrollToAndClick(botName)
    }

    private fun navigateBackToBotList(expectedBotName: String) {
        runCatching { Espresso.closeSoftKeyboard() }
        composeRule.waitForIdle()
        repeat(3) {
            if (composeRule.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isEmpty()) {
                waitForScrollableText(expectedBotName, 15_000L)
                return
            }
            Espresso.pressBack()
            composeRule.waitForIdle()
        }
        waitForScrollableText(expectedBotName, 15_000L)
    }

    private fun editableTextOfTag(tag: String): String {
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true).fetchSemanticsNode()
        return node.config.getOrNull(SemanticsProperties.EditableText)?.text.orEmpty()
    }

    private fun waitForCondition(timeoutMs: Long, predicate: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (predicate()) return true
            Thread.sleep(200L)
        }
        return false
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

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
        var step = 0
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
            if (primaryIdx != null && step > 0) {
                val swipeDownNow = step % 4 == 0
                runCatching {
                    scrollables[primaryIdx].performTouchInput {
                        if (swipeDownNow) swipeDown() else swipeUp()
                    }
                }
                composeRule.waitForIdle()
                if (hasAnyNodeWithText(text)) return true
            }
            step += 1
            Thread.sleep(300L)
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

    private fun safeVisibleLabels(): List<String> {
        val root = runCatching { composeRule.onRoot(useUnmergedTree = true).fetchSemanticsNode() }.getOrNull()
            ?: return emptyList()
        val out = LinkedHashSet<String>()
        fun walk(node: SemanticsNode) {
            if (out.size >= 14) return
            node.config.getOrNull(SemanticsProperties.Text)?.forEach { item ->
                val trimmed = item.text.trim()
                if (trimmed.isNotEmpty() && trimmed.length <= 48) {
                    out.add(trimmed)
                }
            }
            node.config.getOrNull(SemanticsProperties.ContentDescription)?.forEach { desc ->
                val trimmed = desc.trim()
                if (trimmed.isNotEmpty() && trimmed.length <= 48) {
                    out.add(trimmed)
                }
            }
            for (child in node.children) {
                walk(child)
            }
        }
        walk(root)
        return out.toList()
    }
}
