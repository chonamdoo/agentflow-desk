package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.core.model.MobileScope
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class PersonalAssistCapabilityRealServerE2eTest {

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
    fun unavailablePersonalAssistCapabilityStaysBlockedWithZeroCardsAgainstRealServer() {
        val args = readServerArgs()

        val snapshot = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/snapshot")
        assertEquals(200, snapshot.status)
        val replyStyleState = json.parseToJsonElement(snapshot.body)
            .jsonObject["capabilities"]
            ?.jsonObject?.get("items")
            ?.jsonObject?.get("personal_assist.reply_style")
            ?.jsonObject?.get("state")
            ?.jsonPrimitive?.contentOrNull
        assertEquals("unavailable", replyStyleState)

        val contextResp = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/personal-assist/context")
        assertEquals(503, contextResp.status)

        val draftResp = rawCall(
            args.serverUrl,
            args.ownerToken,
            "POST",
            "/api/personal-assist/drafts",
            """{"clientRequestId":"e2e-blocked-1","input":"감사 인사"}""",
        )
        assertEquals(503, draftResp.status)

        val enableResp = rawCall(
            args.serverUrl,
            args.ownerToken,
            "PATCH",
            "/api/settings",
            """{"personalAssist":{"replyStyleEnabled":true}}""",
        )
        assertEquals(409, enableResp.status)

        val pairUri = issuePairUri(args, MobileScope.MOBILE_STANDARD.wire)
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(intent) {
            completeInitialPairing()
            composeRule.waitUntil(15_000L) {
                composeRule.onAllNodes(isSelectable() and hasContentDescription("확인")).fetchSemanticsNodes().isNotEmpty()
            }
            composeRule.onNode(isSelectable() and hasContentDescription("확인")).performClick()
            composeRule.onNodeWithContentDescription("설정").assertIsDisplayed().performClick()
            waitForScrollableText("일반", 15_000L)
            scrollToAndClick("일반")
            waitForScrollableText("앱 정보", 15_000L)

            composeRule.waitUntil(timeoutMillis = 15_000L) {
                composeRule.onAllNodesWithTag("reply-style-unavailable").fetchSemanticsNodes().isNotEmpty()
            }
            for (forbidden in listOf("개인 답장 예문", "답장 초안 작성", "예문 저장", "이번만 적용", "초안 만들기")) {
                composeRule.onAllNodesWithText(forbidden).assertCountEquals(0)
            }

            val revokeOutcome = rawCall(args.serverUrl, args.ownerToken, "DELETE", "/api/network/devices")
            assertEquals(200, revokeOutcome.status)
            composeRule.waitForIdle()
            for (forbidden in listOf("개인 답장 예문", "답장 초안 작성", "예문 저장", "이번만 적용", "초안 만들기")) {
                composeRule.onAllNodesWithText(forbidden).assertCountEquals(0)
            }
        }

        val postContextResp = rawCall(args.serverUrl, args.ownerToken, "GET", "/api/personal-assist/context")
        assertEquals(503, postContextResp.status)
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
        assertTrue("Pairing failed against real server", !hasAnyNodeWithText("연결하지 못했습니다"))
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("생체 인증 없이 완료", "완료"), 15_000L)
            scrollToAndClick(doneBtn)
        }
        waitForText("연결됨", 15_000L)
        waitForScrollableText("대화로", 15_000L)
        scrollToAndClick("대화로")
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        runCatching { composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyNodeWithText(text) }
    }

    private fun waitForScrollableText(text: String, timeoutMs: Long) {
        val deadline = System.currentTimeMillis() + timeoutMs
        var step = 0
        while (System.currentTimeMillis() < deadline) {
            if (hasAnyNodeWithText(text)) return
            val scrollables = composeRule.onAllNodes(hasScrollAction())
            val nodes = scrollables.fetchSemanticsNodes()
            for (index in nodes.indices) {
                if (runCatching { scrollables[index].performScrollToNode(hasText(text)) }.isSuccess) {
                    composeRule.waitForIdle()
                    if (hasAnyNodeWithText(text)) return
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
                if (hasAnyNodeWithText(text)) return
            }
            step += 1
            Thread.sleep(250L)
        }
        waitForText(text, 1_000L)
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
        throw AssertionError("Timed out waiting for any of $labels")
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
        target.assertIsDisplayed()
        target.performClick()
        composeRule.waitForIdle()
    }
}
