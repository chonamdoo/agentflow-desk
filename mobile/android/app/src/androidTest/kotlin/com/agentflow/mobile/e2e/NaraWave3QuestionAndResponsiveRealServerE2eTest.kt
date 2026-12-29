package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.view.KeyEvent
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL
import kotlin.math.abs
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class NaraWave3QuestionAndResponsiveRealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    private fun httpRequest(
        baseUrl: String,
        path: String,
        method: String,
        token: String,
        jsonBody: String? = null,
    ): Pair<Int, String> {
        val conn = (URL("${baseUrl.trimEnd('/')}$path").openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 10_000
            readTimeout = 10_000
            if (token.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $token")
            }
            if (jsonBody != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
            }
        }
        if (jsonBody != null) {
            OutputStreamWriter(conn.outputStream, Charsets.UTF_8).use { it.write(jsonBody) }
        }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
        conn.disconnect()
        return code to body
    }

    private fun findSessionInSnapshot(snapshotBody: String, sessionId: String): JSONObject? {
        val root = JSONObject(snapshotBody)
        val topSessions = root.optJSONArray("sessions")
        if (topSessions != null) {
            for (i in 0 until topSessions.length()) {
                val item = topSessions.optJSONObject(i) ?: continue
                if (item.optString("id") == sessionId) return item
            }
        }
        val projects = root.optJSONArray("projects")
        if (projects != null) {
            for (i in 0 until projects.length()) {
                val projectSessions = projects.optJSONObject(i)?.optJSONArray("sessions") ?: continue
                for (j in 0 until projectSessions.length()) {
                    val item = projectSessions.optJSONObject(j) ?: continue
                    if (item.optString("id") == sessionId) return item
                }
            }
        }
        return null
    }

    private fun verifyRealServerQuestionContract(baseUrl: String, token: String): Pair<Boolean, String> {
        val (healthCode, _) = httpRequest(baseUrl, "/api/health", "GET", token)
        assertEquals("Live af-desk-server /api/health must return HTTP 200", 200, healthCode)

        val (createCode, createBody) = httpRequest(
            baseUrl = baseUrl,
            path = "/api/sessions",
            method = "POST",
            token = token,
            jsonBody = """{"provider":"codex","role":"agent","autonomy":"plan_only","cwd":"/tmp","title":"Wave 3 Android Real Server Question Probe"}""",
        )
        assertTrue("POST /api/sessions must succeed, got $createCode: $createBody", createCode in 200..299)
        val createdJson = JSONObject(createBody)
        val sessionId = createdJson.optString("id").ifBlank { createdJson.optJSONObject("session")?.optString("id").orEmpty() }
        assertTrue("POST /api/sessions must return session id", sessionId.isNotBlank())

        val (detailCode, detailBody) = httpRequest(baseUrl, "/api/sessions/$sessionId", "GET", token)
        assertEquals("GET /api/sessions/{id} must return HTTP 200: $detailBody", 200, detailCode)

        val (snapshotCode, snapshotBody) = httpRequest(baseUrl, "/api/snapshot", "GET", token)
        assertEquals("GET /api/snapshot must return HTTP 200", 200, snapshotCode)
        assertNotNull(
            "Projectless session $sessionId must appear in /api/snapshot for drawer and search",
            findSessionInSnapshot(snapshotBody, sessionId),
        )

        val (pinCode, pinBody) = httpRequest(
            baseUrl = baseUrl,
            path = "/api/sessions/$sessionId",
            method = "PATCH",
            token = token,
            jsonBody = """{"pinned":true}""",
        )
        assertEquals("PATCH /api/sessions/{id} pin must return HTTP 200: $pinBody", 200, pinCode)
        val pinnedAt = JSONObject(pinBody).optString("pinnedAt")
        assertTrue("pinnedAt must be populated after pin: $pinBody", pinnedAt.isNotBlank())

        val (pinnedSnapshotCode, pinnedSnapshotBody) = httpRequest(baseUrl, "/api/snapshot", "GET", token)
        assertEquals("GET /api/snapshot after pin must return HTTP 200", 200, pinnedSnapshotCode)
        val pinnedSnapshotSession = findSessionInSnapshot(pinnedSnapshotBody, sessionId)
        assertNotNull("Pinned target session $sessionId must exist in /api/snapshot", pinnedSnapshotSession)
        assertEquals(
            "Snapshot target session pinnedAt must match PATCH response",
            pinnedAt,
            pinnedSnapshotSession?.optString("pinnedAt"),
        )

        val (unpinCode, unpinBody) = httpRequest(
            baseUrl = baseUrl,
            path = "/api/sessions/$sessionId",
            method = "PATCH",
            token = token,
            jsonBody = """{"pinned":false}""",
        )
        assertEquals("PATCH /api/sessions/{id} unpin must return HTTP 200: $unpinBody", 200, unpinCode)
        assertTrue("pinnedAt must be cleared after unpin: $unpinBody", JSONObject(unpinBody).isNull("pinnedAt"))

        val (unpinnedSnapshotCode, unpinnedSnapshotBody) = httpRequest(baseUrl, "/api/snapshot", "GET", token)
        assertEquals("GET /api/snapshot after unpin must return HTTP 200", 200, unpinnedSnapshotCode)
        val unpinnedSnapshotSession = findSessionInSnapshot(unpinnedSnapshotBody, sessionId)
        assertNotNull("Unpinned target session $sessionId must exist in /api/snapshot", unpinnedSnapshotSession)
        assertTrue(
            "Snapshot target session pinnedAt must be cleared after unpin",
            unpinnedSnapshotSession!!.isNull("pinnedAt") || unpinnedSnapshotSession.optString("pinnedAt").isBlank(),
        )

        val (respondCode, respondBody) = httpRequest(
            baseUrl = baseUrl,
            path = "/api/sessions/$sessionId/respond",
            method = "POST",
            token = token,
            jsonBody = """{"requestId":"req-nonexistent-wave3","answers":{"q1":["opt1"]}}""",
        )
        assertTrue(
            "POST /api/sessions/{id}/respond without pending request must return 400/404/409, got $respondCode: $respondBody",
            respondCode == 400 || respondCode == 404 || respondCode == 409,
        )

        val (liveCode, liveBody) = httpRequest(
            baseUrl = baseUrl,
            path = "/api/sessions/$sessionId/live-surfaces",
            method = "GET",
            token = token,
        )
        assertEquals(
            "GET /api/sessions/{id}/live-surfaces must return HTTP 200, got $liveCode: $liveBody",
            200,
            liveCode,
        )
        val liveListJson = JSONObject(liveBody)
        assertTrue(
            "GET /api/sessions/{id}/live-surfaces must return surfaces array: $liveBody",
            liveListJson.has("surfaces"),
        )
        val snapshotJson = JSONObject(snapshotBody)
        val chromeState = snapshotJson
            .optJSONObject("capabilities")
            ?.optJSONObject("items")
            ?.optJSONObject("live.chrome")
            ?.optString("state")
        val surfaceState = snapshotJson
            .optJSONObject("capabilities")
            ?.optJSONObject("items")
            ?.optJSONObject("live.surface")
            ?.optString("state")
        val liveSurfaceAvailable = surfaceState == "available" && chromeState == "available"
        if (liveSurfaceAvailable) {
            val (postLiveCode, postLiveBody) = httpRequest(
                baseUrl = baseUrl,
                path = "/api/sessions/$sessionId/live-surfaces",
                method = "POST",
                token = token,
                jsonBody = """{"kind":"chrome","viewerMode":"mobile_single","maxFps":10}""",
            )
            assertTrue(
                "POST /api/sessions/{id}/live-surfaces must succeed when available, got $postLiveCode: $postLiveBody",
                postLiveCode in 200..299,
            )
            val createdSurfaceId = JSONObject(postLiveBody).optString("surfaceId")
            assertTrue("POST live-surfaces must return surfaceId", createdSurfaceId.isNotBlank())
            val (deleteLiveCode, deleteLiveBody) = httpRequest(
                baseUrl = baseUrl,
                path = "/api/live-surfaces/$createdSurfaceId",
                method = "DELETE",
                token = token,
            )
            assertTrue(
                "DELETE /api/live-surfaces/{id} must succeed, got $deleteLiveCode: $deleteLiveBody",
                deleteLiveCode in 200..299,
            )
        } else {
            assertEquals(
                "Live surfaces list must be empty when capability is disabled: $liveBody",
                0,
                liveListJson.getJSONArray("surfaces").length(),
            )
        }
        return liveSurfaceAvailable to sessionId
    }

    @Test
    fun responsiveShellNavigationAndBackHandlingWorkAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val serverUrl = args.getString("afdesk_server_url")?.trim().orEmpty().trimEnd('/')
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        val token = args.getString("afdesk_token")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) { "Missing instrumentation argument 'afdesk_pair_uri'" }
        require(serverUrl.isNotEmpty()) { "Missing instrumentation argument 'afdesk_server_url'" }
        val (liveSurfaceAvailable, probeSessionId) = verifyRealServerQuestionContract(serverUrl, token)

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        composeRule.withRealServerMainActivity(launchIntent) {
            completeInitialPairing()

            composeRule.waitUntil(timeoutMillis = 20_000L) {
                hasAnyTag("nara-adaptive-shell-wide") ||
                    hasAnyTag("nara-adaptive-shell-medium") ||
                    hasAnyTag("nara-adaptive-shell-narrow") ||
                    hasAnyContentDescription("빠른 메뉴 열기") ||
                    hasAnyNodeWithText("프로젝트")
            }

            if (hasAnyTag("nara-adaptive-shell-wide") ||
                hasAnyTag("nara-adaptive-shell-medium") ||
                hasAnyTag("nara-adaptive-shell-narrow")
            ) {
                if (hasAnyTag("nara-nav-toggle")) {
                    composeRule.onNodeWithTag("nara-nav-toggle").assertIsDisplayed().performClick()
                    waitForTag("nara-nav-drawer", timeoutMs = 5_000L)
                    composeRule.onNodeWithTag("nara-responsive-nav-pane").assertIsDisplayed()
                    composeRule.onAllNodesWithText("대화").onFirst().assertIsDisplayed()
                    composeRule.onAllNodesWithText("새 대화").onFirst().assertIsDisplayed()
                    verifyUiPinRoundTrip(
                        serverUrl = serverUrl,
                        token = token,
                        sessionId = probeSessionId,
                        unpinnedRowTag = "nav-pane-recent-row-$probeSessionId",
                        pinnedRowTag = "nav-pane-pinned-row-$probeSessionId",
                        pinnedHeaderTag = "nav-pane-pinned-section-header",
                    )
                    InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
                    composeRule.waitUntil(timeoutMillis = 5_000L) {
                        !hasAnyTag("nara-nav-drawer")
                    }
                } else {
                    composeRule.onNodeWithTag("nara-persistent-sidebar").assertIsDisplayed()
                    composeRule.onAllNodesWithText("대화").onFirst().assertIsDisplayed()
                    composeRule.onAllNodesWithText("새 대화").onFirst().assertIsDisplayed()
                    verifyUiPinRoundTrip(
                        serverUrl = serverUrl,
                        token = token,
                        sessionId = probeSessionId,
                        unpinnedRowTag = "nav-pane-recent-row-$probeSessionId",
                        pinnedRowTag = "nav-pane-pinned-row-$probeSessionId",
                        pinnedHeaderTag = "nav-pane-pinned-section-header",
                    )
                }
                if (hasAnyTag("nara-right-panel-toggle") && !hasAnyTag("nara-docked-right-panel")) {
                    composeRule.onNodeWithTag("nara-right-panel-toggle").assertIsDisplayed().performClick()
                    waitForTag("nara-overlay-right-panel", timeoutMs = 5_000L)
                    InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
                    composeRule.waitUntil(timeoutMillis = 5_000L) {
                        !hasAnyTag("nara-overlay-right-panel")
                    }
                }
            } else {
                composeRule.waitUntil(timeoutMillis = 15_000L) {
                    composeRule.onAllNodes(hasContentDescription("프로젝트")).fetchSemanticsNodes().isNotEmpty()
                }
                waitForTag("home-top-chrome", timeoutMs = 10_000L)
                val homeBounds = composeRule.onNodeWithTag("home-top-chrome").getUnclippedBoundsInRoot()
                val homeHeight = (homeBounds.bottom - homeBounds.top).value

                composeRule.onAllNodesWithContentDescription("확인").onFirst().performClick()
                composeRule.waitForIdle()
                waitForTag("agentflow-top-bar", timeoutMs = 10_000L)
                val boardBounds = composeRule.onAllNodesWithTag("agentflow-top-bar").onFirst().getUnclippedBoundsInRoot()
                val boardHeight = (boardBounds.bottom - boardBounds.top).value

                composeRule.onAllNodesWithContentDescription("프로젝트").onFirst().performClick()
                composeRule.waitForIdle()
                waitForTag("agentflow-top-bar", timeoutMs = 10_000L)
                val projectsBounds = composeRule.onAllNodesWithTag("agentflow-top-bar").onFirst().getUnclippedBoundsInRoot()
                val projectsHeight = (projectsBounds.bottom - projectsBounds.top).value

                assertTrue(
                    "Root tabs must share top bar height: home=$homeHeight board=$boardHeight projects=$projectsHeight",
                    abs(homeHeight - boardHeight) <= 1.5f && abs(homeHeight - projectsHeight) <= 1.5f,
                )
                assertTrue(
                    "Root tabs must share top bar top position: home=${homeBounds.top.value} board=${boardBounds.top.value} projects=${projectsBounds.top.value}",
                    abs(homeBounds.top.value - boardBounds.top.value) <= 1.5f &&
                        abs(homeBounds.top.value - projectsBounds.top.value) <= 1.5f,
                )
                verifyUiPinRoundTrip(
                    serverUrl = serverUrl,
                    token = token,
                    sessionId = probeSessionId,
                    unpinnedRowTag = "projects-general-row-$probeSessionId",
                    pinnedRowTag = "projects-pinned-row-$probeSessionId",
                    pinnedHeaderTag = "projects-pinned-section-header",
                )
                composeRule.onAllNodesWithContentDescription("확인").onFirst().assertIsDisplayed()
            }

            if (!liveSurfaceAvailable) {
                assertTrue("live-surface-chip must stay hidden when disabled", !hasAnyTag("live-surface-chip"))
                assertTrue("nara-live-activity-device must stay hidden when disabled", !hasAnyTag("nara-live-activity-device"))
                assertTrue("live-surface-overlay must stay hidden when disabled", !hasAnyTag("live-surface-overlay"))
                assertTrue("live-surface-error-notice must stay hidden when disabled", !hasAnyTag("live-surface-error-notice"))
                assertTrue("live-surface-open-failure must stay hidden when disabled", !hasAnyTag("live-surface-open-failure"))
            }
        }
    }

    private fun completeInitialPairing() {
        waitForText("호스트 확인", timeoutMs = 20_000L)
        composeRule.onAllNodesWithText("1 / 4").onFirst().assertIsDisplayed()
        val step1Button = if (waitForAnyScrollableText(listOf("코드가 같습니다", "주소가 같습니다"), timeoutMs = 10_000L) == "코드가 같습니다") {
            "코드가 같습니다"
        } else {
            "주소가 같습니다"
        }
        scrollToAndClick(step1Button)

        waitForText("QR 읽기", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("호스트 확인하고 연결"), timeoutMs = 15_000L)
        scrollToAndClick("호스트 확인하고 연결")

        waitForText("이 기기의 권한", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("이 권한으로 연결"), timeoutMs = 15_000L)
        scrollToAndClick("이 권한으로 연결")

        composeRule.waitUntil(timeoutMillis = 25_000L) {
            hasAnyNodeWithText("권한 등록") || hasAnyNodeWithText("연결하지 못했습니다") || hasAnyNodeWithText("연결됨")
        }
        if (hasAnyNodeWithText("연결하지 못했습니다")) {
            throw AssertionError("Pairing failed against real server during registration step")
        }
        if (hasAnyNodeWithText("권한 등록")) {
            val doneBtn = waitForAnyScrollableText(listOf("완료", "생체 인증 없이 완료"), timeoutMs = 15_000L)
            scrollToAndClick(doneBtn)
        }

        waitForText("연결됨", timeoutMs = 15_000L)
        waitForAnyScrollableText(listOf("대화로"), timeoutMs = 15_000L)
        scrollToAndClick("대화로")
    }

    private fun verifyUiPinRoundTrip(
        serverUrl: String,
        token: String,
        sessionId: String,
        unpinnedRowTag: String,
        pinnedRowTag: String,
        pinnedHeaderTag: String,
    ) {
        if (!hasAnyTag(unpinnedRowTag)) {
            runCatching {
                composeRule.onNode(hasScrollAction()).performScrollToNode(hasTestTag(unpinnedRowTag))
            }
        }
        waitForTag(unpinnedRowTag, timeoutMs = 15_000L)
        composeRule.onNode(
            hasTestTag("nara-pin-button") and hasAnyAncestor(hasTestTag(unpinnedRowTag)),
        ).performClick()

        waitForTag(pinnedHeaderTag, timeoutMs = 10_000L)
        waitForTag(pinnedRowTag, timeoutMs = 10_000L)
        composeRule.onAllNodesWithText("고정됨", substring = true).onFirst().assertIsDisplayed()
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            val (code, body) = httpRequest(serverUrl, "/api/snapshot", "GET", token)
            val target = if (code == 200) findSessionInSnapshot(body, sessionId) else null
            target != null && !target.isNull("pinnedAt") && target.optString("pinnedAt").isNotBlank()
        }

        composeRule.onNode(
            hasTestTag("nara-pin-button") and hasAnyAncestor(hasTestTag(pinnedRowTag)),
        ).performClick()

        composeRule.waitUntil(timeoutMillis = 10_000L) {
            !hasAnyTag(pinnedRowTag) && hasAnyTag(unpinnedRowTag)
        }
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            val (code, body) = httpRequest(serverUrl, "/api/snapshot", "GET", token)
            val target = if (code == 200) findSessionInSnapshot(body, sessionId) else null
            target != null && (target.isNull("pinnedAt") || target.optString("pinnedAt").isBlank())
        }
    }

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyTag(tag) }
    }

    private fun hasAnyTag(tag: String): Boolean =
        composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()

    private fun hasAnyContentDescription(desc: String): Boolean =
        composeRule.onAllNodesWithContentDescription(desc).fetchSemanticsNodes().isNotEmpty()

    private fun waitForText(text: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) { hasAnyNodeWithText(text) }
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        composeRule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun waitForAnyScrollableText(labels: List<String>, timeoutMs: Long): String {
        var matched: String? = null
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            matched = labels.firstOrNull { hasAnyNodeWithText(it) }
            matched != null
        }
        return checkNotNull(matched)
    }

    private fun scrollToAndClick(text: String) {
        val scrollable = composeRule.onAllNodes(hasScrollAction()).fetchSemanticsNodes()
        if (scrollable.isNotEmpty()) {
            runCatching {
                composeRule.onNode(hasScrollAction()).performScrollToNode(hasText(text, substring = true))
            }
        }
        composeRule.onAllNodesWithText(text, substring = true).onFirst().performClick()
    }
}
