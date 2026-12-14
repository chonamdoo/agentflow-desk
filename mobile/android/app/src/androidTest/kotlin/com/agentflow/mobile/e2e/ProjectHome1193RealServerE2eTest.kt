package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextRange
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class ProjectHome1193RealServerE2eTest {
    @get:Rule
    val composeRule = createEmptyComposeRule()

    @Test
    fun homeNeutralStartersDraftConflictAndUndoKeepZeroSendsAgainstRealServer() {
        val args = InstrumentationRegistry.getArguments()
        val pairUri = args.getString("afdesk_pair_uri")?.trim().orEmpty()
        require(pairUri.isNotEmpty()) {
            "Missing instrumentation argument 'afdesk_pair_uri'; run via cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools -- mobile-real-server-ui-e2e --platform android"
        }

        val context = ApplicationProvider.getApplicationContext<Context>()
        val launchIntent = Intent(Intent.ACTION_VIEW, Uri.parse(pairUri), context, MainActivity::class.java)

        ActivityScenario.launch<MainActivity>(launchIntent).use {
            completeInitialPairing()

            waitForTag("home-starter-list", timeoutMs = 20_000L)
            composeRule.onNodeWithTag("home-starter-group").assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithTag("home-starter-row-continue-project").performScrollTo().assertIsDisplayed()
            assertZeroSends()

            val polishPrompt = "아래 메모를 읽는 사람이 이해하기 쉽게 자연스럽게 다듬어 주세요."
            val todoPrompt = "해야 할 일을 우선순위와 순서대로 정리해 주세요."

            composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
            composeRule.waitForIdle()
            assertEquals(polishPrompt, composerText())
            assertEquals(TextRange(polishPrompt.length), composerSelection())
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-undo-button").performClick()
            composeRule.waitForIdle()
            assertEquals("", composerText())
            composeRule.onAllNodesWithTag("home-starter-undo-banner").assertCountEquals(0)
            assertZeroSends()

            val existingDraft = "  기존 메모 초안  "
            composeRule.onNodeWithTag("unified-composer-input").performTextReplacement(existingDraft)
            composeRule.waitForIdle()
            assertEquals(existingDraft, composerText())

            composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("starter-conflict-dialog").assertIsDisplayed()
            composeRule.onNodeWithText("이어 붙이기").assertIsDisplayed()
            composeRule.onNodeWithText("덮어쓰기").assertIsDisplayed()
            composeRule.onNodeWithText("취소").assertIsDisplayed()

            composeRule.onNodeWithTag("starter-conflict-cancel").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onAllNodesWithTag("starter-conflict-dialog").assertCountEquals(0)
            assertEquals(existingDraft, composerText())
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-row-organize-todos").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("starter-conflict-append").performScrollTo().performClick()
            composeRule.waitForIdle()
            val expectedAppended = "$existingDraft\n$todoPrompt"
            assertEquals(expectedAppended, composerText())
            assertEquals(TextRange(expectedAppended.length), composerSelection())
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-undo-button").performClick()
            composeRule.waitForIdle()
            assertEquals(existingDraft, composerText())
            composeRule.onAllNodesWithTag("home-starter-undo-banner").assertCountEquals(0)
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-row-polish-writing").performScrollTo().performClick()
            composeRule.waitForIdle()
            composeRule.onNodeWithTag("starter-conflict-overwrite").performScrollTo().performClick()
            composeRule.waitForIdle()
            assertEquals(polishPrompt, composerText())
            assertEquals(TextRange(polishPrompt.length), composerSelection())
            composeRule.onNodeWithTag("home-starter-undo-banner").assertIsDisplayed()
            assertZeroSends()

            composeRule.onNodeWithTag("home-starter-undo-button").performClick()
            composeRule.waitForIdle()
            assertEquals(existingDraft, composerText())
            composeRule.onAllNodesWithTag("home-starter-undo-banner").assertCountEquals(0)
            assertZeroSends()
        }
    }

    private fun completeInitialPairing() {
        val pairingLabels = listOf(
            "코드가 같습니다",
            "주소가 같습니다",
            "호스트 확인하고 연결",
            "이 권한으로 연결",
            "생체 인증 없이 완료",
            "완료",
            "홈으로",
        )
        val deadlineMs = System.currentTimeMillis() + 45_000L
        while (System.currentTimeMillis() < deadlineMs) {
            if (hasAnyNodeWithTag("home-starter-list") &&
                !hasAnyNodeWithText("코드가 같습니다") &&
                !hasAnyNodeWithText("주소가 같습니다") &&
                !hasAnyNodeWithText("홈으로")
            ) {
                break
            }
            var clicked = false
            for (label in pairingLabels) {
                if (hasAnyNodeWithText(label)) {
                    composeRule.onAllNodesWithText(label).onFirst().performClick()
                    composeRule.waitForIdle()
                    clicked = true
                    break
                }
            }
            if (!clicked) {
                Thread.sleep(300L)
            }
        }
    }

    private fun composerText(): String =
        composeRule.onNodeWithTag("unified-composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.EditableText]
            .text

    private fun composerSelection(): TextRange =
        composeRule.onNodeWithTag("unified-composer-input")
            .fetchSemanticsNode()
            .config[SemanticsProperties.TextSelectionRange]

    private fun assertZeroSends() {
        composeRule.onAllNodesWithTag("home-idle-scroll").assertCountEquals(1)
        composeRule.onAllNodesWithText("전달하는 중…").assertCountEquals(0)
        composeRule.onAllNodesWithText("응답을 기다리는 중…").assertCountEquals(0)
    }

    private fun hasAnyNodeWithText(text: String): Boolean =
        composeRule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun hasAnyNodeWithTag(tag: String): Boolean =
        composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isNotEmpty()

    private fun waitForTag(tag: String, timeoutMs: Long) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            hasAnyNodeWithTag(tag)
        }
    }
}
