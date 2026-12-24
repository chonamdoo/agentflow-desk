package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.BotBrowserStepKind
import com.agentflow.mobile.core.model.BotBrowserStepStatus
import com.agentflow.mobile.core.model.BotBrowserWallAlert
import com.agentflow.mobile.core.model.BotBrowserWallKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BotBrowserAgUiTest {

    @Test
    fun parsesAndReducesDirectAndActivityBrowserEventsIntoBrowserActivityState() {
        val stepOpenRaw = """
            {
              "type": "bot.browser.step",
              "ts": "2026-11-27T01:00:00Z",
              "payload": {
                "botId": "bot-1",
                "runId": "run-1",
                "stepId": "step-1",
                "kind": "open",
                "url": "https://example.com/pricing",
                "origin": "https://example.com",
                "title": "Pricing",
                "status": "succeeded",
                "at": "2026-11-27T01:00:00Z"
              }
            }
        """.trimIndent()

        val shotRaw = """
            {
              "type": "ACTIVITY_SNAPSHOT",
              "messageId": "browser-shot:art-1",
              "activityType": "BOT_BROWSER_SCREENSHOT",
              "content": {
                "botId": "bot-1",
                "runId": "run-1",
                "artifactId": "art-1",
                "url": "https://example.com/pricing",
                "origin": "https://example.com",
                "width": 1280,
                "height": 720,
                "redacted": true,
                "capturedAt": "2026-11-27T01:00:01Z"
              },
              "replace": true,
              "timestamp": 1764205201000
            }
        """.trimIndent()

        val extractRaw = """
            {
              "type": "ACTIVITY_SNAPSHOT",
              "messageId": "browser-step:step-2",
              "activityType": "BOT_BROWSER_STEP",
              "content": {
                "botId": "bot-1",
                "runId": "run-1",
                "stepId": "step-2",
                "kind": "extract",
                "url": "https://example.com/pricing",
                "origin": "https://example.com",
                "status": "succeeded",
                "summary": "Starter plan: $19/mo",
                "at": "2026-11-27T01:00:02Z"
              },
              "replace": true,
              "timestamp": 1764205202000
            }
        """.trimIndent()

        val wallRaw = """
            {
              "type": "bot.browser.wall",
              "ts": "2026-11-27T01:00:03Z",
              "payload": {
                "botId": "bot-1",
                "runId": "run-1",
                "wallKind": "captcha",
                "url": "https://example.com/checkout",
                "origin": "https://example.com",
                "siteEtld1": "example.com",
                "signal": "turnstile_widget",
                "artifactId": "art-2",
                "message": "보안 확인이 필요해 브라우저 작업을 멈췄습니다",
                "at": "2026-11-27T01:00:03Z"
              }
            }
        """.trimIndent()

        var state = AgUiStreamState()
        for (raw in listOf(stepOpenRaw, shotRaw, extractRaw, wallRaw)) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(raw))
        }

        val browser = state.browserActivity
        assertEquals("bot-1", browser.botId)
        assertEquals("run-1", browser.runId)
        assertEquals("https://example.com/checkout", browser.currentUrl)
        assertEquals("https://example.com", browser.verifiedOrigin)
        assertEquals("Pricing", browser.pageTitle)
        assertEquals(2, browser.steps.size)
        assertEquals(BotBrowserStepKind.OPEN, browser.steps[0].kind)
        assertEquals(BotBrowserStepStatus.SUCCEEDED, browser.steps[0].status)
        assertEquals(listOf("Starter plan: $19/mo"), browser.untrustedExtracts)

        assertNotNull(browser.latestScreenshot)
        assertEquals("art-1", browser.latestScreenshot!!.artifactId)
        assertTrue(browser.latestScreenshot!!.redacted)

        assertNotNull(browser.activeWall)
        assertEquals(BotBrowserWallKind.CAPTCHA, browser.activeWall!!.wallKind)
        assertEquals(BotBrowserWallAlert.HEADLINE_KO, browser.activeWall!!.headlineKo)
        assertEquals("art-2", browser.activeWall!!.artifactId)

        val reset = AgUiStateReducer.reduce(
            state,
            AgUiEventParser.parse(
                """{"type":"STATE_SNAPSHOT","snapshot":{"bot":{"state":"IDLE"}},"timestamp":1764205210000}""",
            ),
        )
        assertNull(reset.browserActivity.activeWall)
        assertTrue(reset.browserActivity.steps.isEmpty())
    }
}
