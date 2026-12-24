package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.AppReleaseUpdateScreen
import com.agentflow.mobile.ui.screens.AppUpdateHomeNoticeBanner
import com.agentflow.mobile.update.AppReleaseAvailability
import com.agentflow.mobile.update.AppReleaseChannel
import com.agentflow.mobile.update.AppReleaseCheckOutcome
import com.agentflow.mobile.update.AppReleaseInstalledBuild
import com.agentflow.mobile.update.AppReleaseLastKnownStatus
import com.agentflow.mobile.update.AppReleasePhase
import com.agentflow.mobile.update.AppReleaseUpdateReducer
import com.agentflow.mobile.update.AppReleaseUpdateUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.ExperimentalCoroutinesApi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class AppReleaseUpdateStateAndUiTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val testBuild = AppReleaseInstalledBuild(
        versionName = "0.7.12",
        versionCode = 25L,
        packageName = "com.agentflow.mobile",
    )

    private fun sampleRelease(
        version: String = "0.7.13",
        versionCode: Long? = 26L,
    ) = AppReleaseAvailability(
        versionName = version,
        versionCode = versionCode,
        channel = AppReleaseChannel.GOOGLE_PLAY,
        summary = "답장 칸의 테두리와 업데이트 안내를 개선했어요.",
        releaseNotes = persistentListOf(
            "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
            "Google Play 업데이트 안내를 확인할 수 있습니다.",
        ),
        checkedAtEpochMs = 1_765_000_000_000L,
    )

    @Test
    fun reducerGuardsNonCheckingStateDropsStaleOutcomesAndRejectsDowngradesOrBlankVersions() {
        val initial = AppReleaseUpdateUiState(installedBuild = testBuild)
        val ignoredWhileIdle = AppReleaseUpdateReducer.applyCheckOutcome(
            state = initial,
            requestId = 0L,
            outcome = AppReleaseCheckOutcome.Available(sampleRelease("0.7.13", 26L)),
        )
        assertEquals(AppReleasePhase.Idle, ignoredWhileIdle.phase)

        val started1 = AppReleaseUpdateReducer.beginCheck(initial)
        assertNotNull(started1)
        val (checking1, req1) = started1!!
        assertEquals(AppReleasePhase.Checking, checking1.phase)
        assertNull(AppReleaseUpdateReducer.beginCheck(checking1))

        val availableState = AppReleaseUpdateReducer.applyCheckOutcome(
            state = checking1,
            requestId = req1,
            outcome = AppReleaseCheckOutcome.Available(sampleRelease("  0.7.13  ", 26L)),
        )
        assertTrue(availableState.phase is AppReleasePhase.Available)
        assertEquals("0.7.13", availableState.availableRelease?.versionName)
        assertTrue(availableState.shouldShowHomeNotice)
        assertEquals(AppReleaseLastKnownStatus.AVAILABLE, availableState.lastSuccess?.status)
        assertEquals("0.7.13", availableState.lastSuccess?.availableVersionName)

        val ignoredWhileAlreadyAvailable = AppReleaseUpdateReducer.applyCheckOutcome(
            state = availableState,
            requestId = req1,
            outcome = AppReleaseCheckOutcome.Current(1_765_000_000_500L),
        )
        assertTrue(ignoredWhileAlreadyAvailable.phase is AppReleasePhase.Available)

        val (checking2, req2) = AppReleaseUpdateReducer.beginCheck(availableState)!!
        val ignoredStale = AppReleaseUpdateReducer.applyCheckOutcome(
            state = checking2,
            requestId = req1,
            outcome = AppReleaseCheckOutcome.Current(1_765_000_001_000L),
        )
        assertEquals(AppReleasePhase.Checking, ignoredStale.phase)

        val failedState = AppReleaseUpdateReducer.applyCheckOutcome(
            state = checking2,
            requestId = req2,
            outcome = AppReleaseCheckOutcome.Unavailable("오프라인 상태입니다."),
        )
        assertTrue(failedState.phase is AppReleasePhase.Error)
        assertEquals(AppReleaseLastKnownStatus.AVAILABLE, failedState.lastSuccess?.status)
        assertEquals("0.7.13", failedState.lastSuccess?.availableVersionName)
        assertFalse(failedState.shouldShowHomeNotice)

        val invalidCandidates = listOf(
            sampleRelease("   ", 26L),
            sampleRelease(" ${testBuild.versionName} ", 26L),
            sampleRelease("0.7.13", 25L),
            sampleRelease("0.7.11", 24L),
        )
        invalidCandidates.forEach { bad ->
            val (checkingBad, reqBad) = AppReleaseUpdateReducer.beginCheck(failedState)!!
            val rejected = AppReleaseUpdateReducer.applyCheckOutcome(
                state = checkingBad,
                requestId = reqBad,
                outcome = AppReleaseCheckOutcome.Available(bad),
            )
            assertTrue("Expected Error for $bad", rejected.phase is AppReleasePhase.Error)
        }
    }

    @Test
    fun openingUpdateNoticeAndDismissingLaterPreservesDraftAndAttachments() {
        var showingUpdates by mutableStateOf(false)
        var draft by mutableStateOf("초안 내용이 그대로 남아야 합니다")
        val attachments = listOf(
            ChatAttachmentDraft(
                id = "att-1",
                name = "note.txt",
                mimeType = "text/plain",
                dataBase64 = "aGk=",
                sizeBytes = 2L,
            ),
        )
        var updateState by mutableStateOf(
            AppReleaseUpdateUiState(
                installedBuild = testBuild,
                phase = AppReleasePhase.Available(sampleRelease("0.7.13", 26L)),
                alertsEnabled = true,
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    if (showingUpdates) {
                        AppReleaseUpdateScreen(
                            state = updateState,
                            onCheckForUpdates = {},
                            onToggleReleaseNotes = {},
                            onOpenGuideSheet = {},
                            onCloseGuideSheet = {},
                            onToggleDefer = {
                                val (next, deferred) = AppReleaseUpdateReducer.toggleDeferCurrentVersion(updateState)
                                updateState = next
                                if (deferred) showingUpdates = false
                            },
                            onToggleAlerts = {},
                            onBack = { showingUpdates = false },
                        )
                    } else {
                        Column(modifier = Modifier.fillMaxSize()) {
                            if (updateState.shouldShowHomeNotice) {
                                AppUpdateHomeNoticeBanner(
                                    versionName = updateState.availableRelease!!.versionName,
                                    onOpenUpdates = { showingUpdates = true },
                                    modifier = Modifier.padding(AgentFlowSpacing.s4u),
                                )
                            }
                            UnifiedChatComposer(
                                value = draft,
                                placeholder = "메시지를 입력하세요",
                                canSend = draft.isNotBlank(),
                                isSending = false,
                                onEdit = { draft = it },
                                onSend = {},
                                onOpenPlus = {},
                                attachments = attachments,
                            )
                        }
                    }
                }
            }
        }

        composeRule.onNodeWithTag("app-update-home-notice").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("app-update-later-button").assertIsDisplayed().performClick()
        composeRule.waitForIdle()

        composeRule.onAllNodesWithTag("app-update-home-notice").assertCountEquals(0)
        composeRule.onNodeWithText("초안 내용이 그대로 남아야 합니다").assertIsDisplayed()
        composeRule.onNodeWithText("note.txt").assertIsDisplayed()
        assertEquals("초안 내용이 그대로 남아야 합니다", draft)
    }
}
