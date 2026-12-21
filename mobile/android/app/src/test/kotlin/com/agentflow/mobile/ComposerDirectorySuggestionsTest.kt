package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import androidx.core.view.drawToBitmap
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.RoomThreadUiState
import com.agentflow.mobile.ui.components.ComposerDirectorySource
import com.agentflow.mobile.ui.components.LocalComposerDirectory
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.screens.RoomThreadScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ComposerDirectorySuggestionsTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val pngMagicHeader = byteArrayOf(
        0x89.toByte(),
        0x50,
        0x4E,
        0x47,
        0x0D,
        0x0A,
        0x1A,
        0x0A,
    )

    private fun sampleBot(
        id: String = "bot-alpha",
        slug: String = "alpha",
        name: String = "Alpha",
    ) = BotSummary(
        botId = id,
        slug = slug,
        displayName = name,
        role = "worker",
        cardState = CardState.IDLE,
        characterState = BotCharacterState.IDLE,
        hueSlot = AgentHueSlot.SLOT_1,
        policyEpoch = 1,
        stateRaw = "active",
        hasServerSlug = true,
    )

    private fun loadedHome(
        bots: List<BotSummary> = emptyList(),
        scope: String = MobileScope.MOBILE_STANDARD.wire,
        connectionLost: Boolean = false,
    ) = HomeUiState(
        activeHost = HostProfile(
            id = "host-1",
            displayName = "Test Desk",
            baseUrl = "https://desk.example",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
            pairedAtEpochMs = 1_700_000_000_000L,
            scope = scope,
        ),
        snapshot = DeskSnapshot(
            serverVersion = "0.8.0",
            generatedAt = "2026-12-21T00:00:00Z",
            estop = EstopState(active = false),
            bots = bots,
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = emptyList(),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = "sess-orch-1",
        ),
        connectionLost = connectionLost,
    )

    private fun suggestionMatcher(text: String) =
        hasText(text, substring = true) and
            hasClickAction() and
            SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button) and
            SemanticsMatcher.keyNotDefined(SemanticsProperties.EditableText)

    private fun suggestionNode(text: String) =
        composeRule.onNode(suggestionMatcher(text))

    private fun suggestionNodes(text: String) =
        composeRule.onAllNodes(suggestionMatcher(text))

    @Test
    fun composerDirectoryTargetHasFilesMatchesContract() {
        assertFalse(ComposerDirectoryTarget.Home.hasFiles)
        assertFalse(ComposerDirectoryTarget.Bot("bot-1").hasFiles)
        assertTrue(ComposerDirectoryTarget.Project("proj-1").hasFiles)
        assertTrue(ComposerDirectoryTarget.Session("sess-1").hasFiles)
    }

    @Test
    fun typingSlashAndSkillPrefixSelectsSkillWithoutSendingAndFiltersInjection() {
        var draft by mutableStateOf("")
        var sends = 0
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { target, skills ->
            requests += target to skills
            Result.success(
                listOf(
                    "review-pr",
                    "deploy-check",
                    "/etc/passwd",
                    "bad skill",
                    "nested/skill",
                    "bad@skill",
                    "bad\"skill",
                    "line1\nline2",
                    "",
                    "   ",
                ),
            )
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sends += 1 },
                        directoryTarget = ComposerDirectoryTarget.Session("sess-1"),
                    )
                }
            }
        }

        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/")
        composeRule.waitForIdle()

        assertTrue(requests.contains(ComposerDirectoryTarget.Session("sess-1") to true))
        assertFalse(requests.any { !it.second })
        suggestionNode("review-pr").assertIsDisplayed()
        suggestionNode("deploy-check").assertIsDisplayed()
        for (rejected in listOf("/etc/passwd", "bad skill", "nested/skill", "bad@skill", "bad\"skill", "line1")) {
            composeRule.onAllNodesWithText(rejected, substring = true).assertCountEquals(0)
        }

        input.performTextReplacement("/skill:rev")
        composeRule.waitForIdle()
        suggestionNode("review-pr").assertIsDisplayed()
        composeRule.onAllNodesWithText("deploy-check", substring = true).assertCountEquals(0)

        suggestionNode("review-pr").performClick()
        composeRule.waitForIdle()

        assertEquals("/skill:review-pr ", draft)
        assertEquals(0, sends)
        suggestionNodes("review-pr").assertCountEquals(0)
    }

    @Test
    fun typingAtMentionInsertsPlainAndQuotedFilePathsWithoutSendingAndFiltersInjection() {
        var draft by mutableStateOf("")
        var sends = 0
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { target, skills ->
            requests += target to skills
            Result.success(
                listOf(
                    "src/Main.kt",
                    "docs/release notes.md",
                    "/etc/shadow",
                    "../secret.txt",
                    "a/../b.txt",
                    "bad@file.txt",
                    "bad\"file.txt",
                    "line1\nline2",
                    "",
                ),
            )
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sends += 1 },
                        directoryTarget = ComposerDirectoryTarget.Project("proj-1"),
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("확인 @src")
        composeRule.waitForIdle()

        assertTrue(requests.contains(ComposerDirectoryTarget.Project("proj-1") to false))
        suggestionNode("Main.kt").assertIsDisplayed()
        for (rejected in listOf("/etc/shadow", "secret.txt", "a/../b.txt", "bad@file.txt", "bad\"file.txt", "line1")) {
            composeRule.onAllNodesWithText(rejected, substring = true).assertCountEquals(0)
        }

        suggestionNode("Main.kt").performClick()
        composeRule.waitForIdle()
        assertEquals("확인 @src/Main.kt ", draft)
        assertEquals(0, sends)

        input.performTextReplacement("검토 @docs")
        composeRule.waitForIdle()
        suggestionNode("release notes.md").assertIsDisplayed().performClick()
        composeRule.waitForIdle()

        assertEquals("검토 @\"docs/release notes.md\" ", draft)
        assertEquals(0, sends)
    }

    @Test
    fun disabledSendingNoHostNullTargetAndNonFileTargetsMakeNoRequests() {
        var draft by mutableStateOf("/")
        var enabled by mutableStateOf(false)
        var isSending by mutableStateOf(false)
        var target by mutableStateOf<ComposerDirectoryTarget?>(ComposerDirectoryTarget.Session("sess-1"))
        var provideHost by mutableStateOf(true)
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { reqTarget, skills ->
            requests += reqTarget to skills
            Result.success(listOf(if (skills) "bot-skill" else "README.md"))
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(
                    LocalComposerDirectory provides if (provideHost) source else null,
                ) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = isSending,
                        onEdit = { draft = it },
                        onSend = {},
                        enabled = enabled,
                        directoryTarget = target,
                    )
                }
            }
        }

        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())
        composeRule.onAllNodesWithText("bot-skill", substring = true).assertCountEquals(0)

        draft = "@"
        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())

        enabled = true
        isSending = true
        draft = "/"
        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())
        composeRule.onAllNodesWithText("bot-skill", substring = true).assertCountEquals(0)

        isSending = false
        provideHost = false
        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())
        composeRule.onAllNodesWithText("bot-skill", substring = true).assertCountEquals(0)

        provideHost = true
        target = null
        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())

        target = ComposerDirectoryTarget.Home
        draft = "@read"
        composeRule.waitForIdle()
        assertFalse(requests.any { !it.second })
        composeRule.onAllNodesWithText("README.md", substring = true).assertCountEquals(0)

        target = ComposerDirectoryTarget.Bot("bot-1")
        draft = "@read"
        composeRule.waitForIdle()
        assertFalse(requests.any { !it.second })
        composeRule.onAllNodesWithText("README.md", substring = true).assertCountEquals(0)

        draft = "/"
        composeRule.waitForIdle()
        assertTrue(requests.contains(ComposerDirectoryTarget.Bot("bot-1") to true))
        suggestionNode("bot-skill").assertIsDisplayed()
    }

    @Test
    fun hostSwitchTargetSwitchAndDismissalRejectStaleResponses() {
        var draft by mutableStateOf("")
        var target by mutableStateOf<ComposerDirectoryTarget>(ComposerDirectoryTarget.Session("sess-1"))
        val deferredHostA = CompletableDeferred<Result<List<String>>>()
        val deferredHostB = CompletableDeferred<Result<List<String>>>()
        val deferredBaseC = CompletableDeferred<Result<List<String>>>()
        val deferredRepaired = CompletableDeferred<Result<List<String>>>()
        val deferredSession1 = CompletableDeferred<Result<List<String>>>()
        val deferredSession2 = CompletableDeferred<Result<List<String>>>()
        val deferredDismissed = CompletableDeferred<Result<List<String>>>()

        var activeSource by mutableStateOf(
            ComposerDirectorySource("host-a", "https://a.example", 1L) { _, _ ->
                deferredHostA.await()
            },
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides activeSource) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = {},
                        directoryTarget = target,
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/")
        composeRule.waitForIdle()

        activeSource = ComposerDirectorySource("host-b", "https://a.example", 1L) { _, _ ->
            deferredHostB.await()
        }
        composeRule.waitForIdle()
        deferredHostA.complete(Result.success(listOf("stale-host-a-skill")))
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("stale-host-a-skill", substring = true).assertCountEquals(0)

        deferredHostB.complete(Result.success(listOf("fresh-host-b-skill")))
        composeRule.waitForIdle()
        suggestionNode("fresh-host-b-skill").assertIsDisplayed()

        activeSource = ComposerDirectorySource("host-b", "https://c.example", 1L) { _, _ ->
            deferredBaseC.await()
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("fresh-host-b-skill", substring = true).assertCountEquals(0)
        deferredBaseC.complete(Result.success(listOf("fresh-base-c-skill")))
        composeRule.waitForIdle()
        suggestionNode("fresh-base-c-skill").assertIsDisplayed()

        activeSource = ComposerDirectorySource("host-b", "https://c.example", 2L) { _, _ ->
            deferredRepaired.await()
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("fresh-base-c-skill", substring = true).assertCountEquals(0)
        deferredRepaired.complete(Result.success(listOf("repaired-skill")))
        composeRule.waitForIdle()
        suggestionNode("repaired-skill").assertIsDisplayed()

        activeSource = ComposerDirectorySource("host-b", "https://c.example", 3L) { reqTarget, _ ->
            if (reqTarget == ComposerDirectoryTarget.Session("sess-1")) {
                deferredSession1.await()
            } else {
                deferredSession2.await()
            }
        }
        composeRule.waitForIdle()
        target = ComposerDirectoryTarget.Session("sess-2")
        composeRule.waitForIdle()
        deferredSession1.complete(Result.success(listOf("stale-session-1-skill")))
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("stale-session-1-skill", substring = true).assertCountEquals(0)

        deferredSession2.complete(Result.success(listOf("fresh-session-2-skill")))
        composeRule.waitForIdle()
        suggestionNode("fresh-session-2-skill").assertIsDisplayed()

        activeSource = ComposerDirectorySource("host-b", "https://c.example", 4L) { _, _ ->
            deferredDismissed.await()
        }
        composeRule.waitForIdle()
        input.performTextReplacement("")
        composeRule.waitForIdle()
        deferredDismissed.complete(Result.success(listOf("late-dismissed-skill")))
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("late-dismissed-skill", substring = true).assertCountEquals(0)
    }

    private fun assertDirectoryDismissalSuppressesLateResponseAndSameScopeTyping(
        dismissWithEscape: Boolean,
    ) {
        var draft by mutableStateOf("")
        var sends = 0
        val target = ComposerDirectoryTarget.Session("sess-dismiss")
        val pendingSkill = CompletableDeferred<Result<List<String>>>()
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        var skillCalls = 0
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { reqTarget, skills ->
            requests += reqTarget to skills
            if (skills) {
                skillCalls += 1
                if (skillCalls == 1) {
                    pendingSkill.await()
                } else {
                    Result.success(listOf("reopened-skill"))
                }
            } else {
                Result.success(listOf("src/Main.kt"))
            }
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sends += 1 },
                        directoryTarget = target,
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/")
        composeRule.waitForIdle()

        assertEquals(listOf(target to true), requests)
        composeRule.onNodeWithTag("composer-directory-panel").assertIsDisplayed()
        composeRule.onNodeWithTag("composer-directory-loading").assertIsDisplayed()

        if (dismissWithEscape) {
            input.assertIsFocused().performKeyInput { pressKey(Key.Escape) }
        } else {
            composeRule.onNodeWithTag("composer-directory-dismiss").assertIsDisplayed().performClick()
        }
        composeRule.waitForIdle()

        composeRule.onAllNodesWithTag("composer-directory-panel").assertCountEquals(0)

        pendingSkill.complete(Result.success(listOf("late-dismissed-skill")))
        composeRule.waitForIdle()

        composeRule.onAllNodesWithTag("composer-directory-panel").assertCountEquals(0)
        suggestionNodes("late-dismissed-skill").assertCountEquals(0)
        composeRule.onAllNodesWithText("late-dismissed-skill", substring = true).assertCountEquals(0)

        input.performTextReplacement("/late")
        composeRule.waitForIdle()

        assertEquals("/late", draft)
        assertEquals(1, requests.size)
        composeRule.onAllNodesWithTag("composer-directory-panel").assertCountEquals(0)
        suggestionNodes("late-dismissed-skill").assertCountEquals(0)
        composeRule.onAllNodesWithText("late-dismissed-skill", substring = true).assertCountEquals(0)

        input.performTextReplacement("/late @src")
        composeRule.waitForIdle()

        assertEquals(2, requests.size)
        assertEquals(target to false, requests.last())
        composeRule.onNodeWithTag("composer-directory-panel").assertIsDisplayed()
        suggestionNode("Main.kt").assertIsDisplayed()

        input.performTextReplacement("")
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("composer-directory-panel").assertCountEquals(0)

        input.performTextReplacement("/")
        composeRule.waitForIdle()

        assertEquals(3, requests.size)
        assertEquals(target to true, requests.last())
        composeRule.onNodeWithTag("composer-directory-panel").assertIsDisplayed()
        suggestionNode("reopened-skill").assertIsDisplayed()
        composeRule.onAllNodesWithText("late-dismissed-skill", substring = true).assertCountEquals(0)
        assertEquals(0, sends)
    }

    @Test
    fun dismissButtonSuppressesLateResponseAndSameScopeTypingUntilNewToken() {
        assertDirectoryDismissalSuppressesLateResponseAndSameScopeTyping(dismissWithEscape = false)
    }

    @Test
    fun escapeKeySuppressesLateResponseAndSameScopeTypingUntilNewToken() {
        assertDirectoryDismissalSuppressesLateResponseAndSameScopeTyping(dismissWithEscape = true)
    }

    @Test
    fun manualPmAndProjectDirectivesArePreservedUntouchedWithoutSending() {
        var draft by mutableStateOf("")
        var sends = 0
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { _, _ ->
            Result.success(listOf("plan", "project-sync"))
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sends += 1 },
                        directoryTarget = ComposerDirectoryTarget.Home,
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/p")
        composeRule.waitForIdle()
        suggestionNode("plan").assertIsDisplayed()

        input.performTextReplacement("/pm Alpha 배포 상태 확인")
        composeRule.waitForIdle()
        assertEquals("/pm Alpha 배포 상태 확인", draft)
        suggestionNodes("plan").assertCountEquals(0)
        suggestionNodes("project-sync").assertCountEquals(0)
        assertEquals(0, sends)

        input.performTextReplacement("/project Alpha 배포 상태 확인")
        composeRule.waitForIdle()
        assertEquals("/project Alpha 배포 상태 확인", draft)
        suggestionNodes("project-sync").assertCountEquals(0)
        assertEquals(0, sends)
    }

    @Test
    fun noPersistentDirectoryControlsOrPlusMenuItemsExist() {
        var draft by mutableStateOf("")
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { target, skills ->
            requests += target to skills
            Result.success(listOf("review-pr"))
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = {},
                        onOpenPlus = {},
                        directoryTarget = ComposerDirectoryTarget.Session("sess-1"),
                    )
                }
            }
        }

        composeRule.waitForIdle()
        assertTrue(requests.isEmpty())
        for (forbidden in listOf("스킬 호출", "스킬", "파일 멘션", "봇 · 파일 멘션")) {
            composeRule.onAllNodesWithText(forbidden, substring = true).assertCountEquals(0)
        }
        composeRule.onAllNodes(hasText("/") and hasClickAction()).assertCountEquals(0)
        composeRule.onAllNodes(hasText("@") and hasClickAction()).assertCountEquals(0)

        composeRule.onNodeWithTag("composer-plus-button").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("입력 도구").assertIsDisplayed()
        composeRule.onNodeWithText("파일 추가").assertIsDisplayed()
        for (forbidden in listOf("스킬 호출", "스킬", "파일 멘션", "봇 · 파일 멘션")) {
            composeRule.onAllNodesWithText(forbidden, substring = true).assertCountEquals(0)
        }
        assertTrue(requests.isEmpty())
    }

    @Test
    fun briefingHomeProjectAndLockStatesEnforceTargetAndPermissionBoundaries() {
        val alphaBot = sampleBot("bot-a", "alpha", "Alpha")
        val projects = listOf(RegisteredProject(projectId = "p-alpha-1", name = "Alpha"))
        var home by mutableStateOf(loadedHome(bots = listOf(alphaBot)))
        var state by mutableStateOf(BriefingUiState(sessionId = "sess-orch-1"))
        var activeScope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var sends = 0
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { target, skills ->
            requests += target to skills
            when {
                skills && target == ComposerDirectoryTarget.Home -> Result.success(listOf("home-skill"))
                skills && target == ComposerDirectoryTarget.Project("p-alpha-1") -> Result.success(listOf("proj-skill"))
                !skills && target == ComposerDirectoryTarget.Project("p-alpha-1") -> Result.success(listOf("README.md"))
                else -> Result.success(emptyList())
            }
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    BriefingScreen(
                        home = home,
                        state = state,
                        unreadCount = 0,
                        pendingConfirmCount = 0,
                        estopActive = false,
                        nowMs = 1_733_700_000_000L,
                        onEdit = { state = BriefingReducer.edit(state, it) },
                        onSend = { sends += 1 },
                        onRetry = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenPairing = {},
                        onOpenApprovals = {},
                        activeScope = activeScope,
                        projects = projects,
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("@")
        composeRule.waitForIdle()
        composeRule.onNodeWithText("@alpha").assertIsDisplayed()
        assertFalse(requests.any { !it.second })

        input.performTextReplacement("/")
        composeRule.waitForIdle()
        assertTrue(requests.contains(ComposerDirectoryTarget.Home to true))
        suggestionNode("home-skill").assertIsDisplayed()

        state = state.copy(selectedProjectId = "p-alpha-1", input = "")
        composeRule.waitForIdle()
        input.performTextReplacement("@")
        composeRule.waitForIdle()
        assertTrue(requests.contains(ComposerDirectoryTarget.Project("p-alpha-1") to false))
        composeRule.onAllNodesWithText("@alpha", substring = true).assertCountEquals(0)
        suggestionNode("README.md").assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals("@README.md ", state.input)
        assertEquals(0, sends)

        val beforeLocked = requests.size
        activeScope = MobileScope.MOBILE_READONLY.wire
        home = loadedHome(bots = listOf(alphaBot), scope = MobileScope.MOBILE_READONLY.wire)
        state = state.copy(input = "/")
        composeRule.waitForIdle()
        assertEquals(beforeLocked, requests.size)
        composeRule.onAllNodesWithText("proj-skill", substring = true).assertCountEquals(0)

        activeScope = MobileScope.MOBILE_STANDARD.wire
        home = loadedHome(bots = listOf(alphaBot), connectionLost = true)
        state = state.copy(input = "@")
        composeRule.waitForIdle()
        assertEquals(beforeLocked, requests.size)
        composeRule.onAllNodesWithText("README.md", substring = true).assertCountEquals(0)

        home = HomeUiState(activeHost = null)
        state = state.copy(input = "/")
        composeRule.waitForIdle()
        assertEquals(beforeLocked, requests.size)
        composeRule.onAllNodesWithText("proj-skill", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("home-skill", substring = true).assertCountEquals(0)
    }

    @Test
    fun projectSessionBotAndRoomSurfacesRespectDirectoryScope() {
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { target, skills ->
            requests += target to skills
            when (target) {
                is ComposerDirectoryTarget.Session -> Result.success(
                    if (skills) listOf("session-skill") else listOf("app/Build.kt"),
                )
                is ComposerDirectoryTarget.Bot -> Result.success(listOf("bot-skill"))
                else -> Result.success(emptyList())
            }
        }

        var surface by mutableStateOf("session")
        var sessionState by mutableStateOf(
            ProjectSessionUiState(
                projectName = "AgentFlow",
                sessionId = "sess-42",
                session = ProjectSessionSummary(
                    sessionId = "sess-42",
                    projectId = "proj-1",
                    title = "세션",
                    status = "idle",
                ),
            ),
        )
        val bot = sampleBot("bot-42", "alpha", "Alpha")
        val botComposerFlow = MutableStateFlow(BotChatComposerState())
        var botScope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var roomState by mutableStateOf(
            RoomThreadUiState(
                roomId = "room-42",
                room = RoomSummary(
                    roomId = "room-42",
                    name = "점검실",
                    mode = "coordinator",
                    memberCount = 1,
                    turnSeq = 1,
                    state = "IDLE",
                    chainStatus = "idle",
                    hopCount = 0,
                    maxHops = 5,
                    members = listOf("bot-42"),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    Box(Modifier.width(360.dp).height(740.dp)) {
                        when (surface) {
                            "session" -> ProjectSessionScreen(
                                state = sessionState,
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                hostMode = HostMode.NORMAL,
                                onEditInput = { sessionState = sessionState.copy(inputText = it) },
                                onSendMessage = {},
                                onLoadModels = { Result.success(emptyList()) },
                                onSelectModel = {},
                                onRetry = {},
                                onBack = {},
                            )
                            "bot" -> BotThreadScreen(
                                bot = bot,
                                live = BotLiveUiState(bot = bot),
                                composerStateFlow = botComposerFlow,
                                inbox = InboxUiState(),
                                nowMs = 1_733_700_000_000L,
                                dispatchInbox = {},
                                formStates = persistentMapOf(),
                                onSubmitForm = { _, _ -> },
                                onEditChatInput = { botComposerFlow.value = botComposerFlow.value.copy(input = it) },
                                onSendChatMessage = {},
                                onLoadModels = { Result.success(emptyList()) },
                                onSelectModel = {},
                                onOpenApproval = {},
                                onBack = {},
                                scope = botScope,
                            )
                            else -> RoomThreadScreen(
                                state = roomState,
                                installedBots = persistentListOf(bot),
                                scope = MobileScope.MOBILE_STANDARD.wire,
                                estopActive = false,
                                hostMode = HostMode.NORMAL,
                                nowMs = 1_733_700_000_000L,
                                onEditInput = { roomState = roomState.copy(composerInput = it) },
                                onInsertMention = {},
                                onSendMessage = {},
                                onRetryDelivery = {},
                                onDiscardDelivery = {},
                                onUpdateRoom = { _, _, _ -> },
                                onStopRoom = {},
                                onRetry = {},
                                onBack = {},
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/")
        composeRule.waitForIdle()
        assertTrue(requests.contains(ComposerDirectoryTarget.Session("sess-42") to true))
        suggestionNode("session-skill").assertIsDisplayed()

        input.performTextReplacement("@app")
        composeRule.waitForIdle()
        assertTrue(requests.contains(ComposerDirectoryTarget.Session("sess-42") to false))
        suggestionNode("Build.kt").assertIsDisplayed()

        surface = "bot"
        composeRule.waitForIdle()
        val beforeBot = requests.size
        composeRule.onNodeWithTag("composer-input").performClick()
        composeRule.onNodeWithTag("composer-input").performTextInput("@app")
        composeRule.waitForIdle()
        assertEquals(beforeBot, requests.size)

        composeRule.onNodeWithTag("composer-input").performTextReplacement("/")
        composeRule.waitForIdle()
        assertTrue(requests.contains(ComposerDirectoryTarget.Bot("bot-42") to true))
        suggestionNode("bot-skill").assertIsDisplayed()

        val beforeBotReadOnly = requests.size
        botScope = MobileScope.MOBILE_READONLY.wire
        botComposerFlow.value = BotChatComposerState(input = "/")
        composeRule.waitForIdle()
        assertEquals(beforeBotReadOnly, requests.size)
        composeRule.onAllNodesWithText("bot-skill", substring = true).assertCountEquals(0)

        surface = "room"
        composeRule.waitForIdle()
        val beforeRoom = requests.size
        composeRule.onNodeWithTag("composer-input").performClick()
        composeRule.onNodeWithTag("composer-input").performTextInput("/")
        composeRule.waitForIdle()
        assertEquals(beforeRoom, requests.size)

        composeRule.onNodeWithTag("composer-input").performTextReplacement("@")
        composeRule.waitForIdle()
        assertEquals(beforeRoom, requests.size)
        composeRule.onNodeWithText("@Alpha").assertIsDisplayed()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun capturesComposerDirectorySuggestionsAt360dpInLightAndDark() {
        var darkTheme by mutableStateOf(false)
        var draft by mutableStateOf("")
        var sends = 0
        val primaryModel = ChatModelOption(
            accountId = "account-1",
            provider = "provider",
            model = "model-pro",
            label = "대표 모델",
            efforts = listOf("medium", "high"),
            defaultEffort = "high",
            effort = "high",
        )
        val alternateModel = ChatModelOption(
            accountId = "account-1",
            provider = "provider",
            model = "model-fast",
            label = "빠른 모델",
            efforts = listOf("low", "medium"),
            defaultEffort = "medium",
            effort = "medium",
        )
        var selectedModel by mutableStateOf<ChatModelOption?>(primaryModel)
        val loadedModelTargets = mutableListOf<String>()
        lateinit var rootView: View
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { _, skills ->
            Result.success(
                if (skills) listOf("review-pr", "deploy-check") else listOf("src/Main.kt"),
            )
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                rootView = LocalView.current
                Surface(
                    modifier = Modifier.width(360.dp),
                    color = AgentFlowTokens.colors.bg,
                ) {
                    CompositionLocalProvider(LocalComposerDirectory provides source) {
                        UnifiedChatComposer(
                            value = draft,
                            placeholder = "메시지를 입력하세요",
                            canSend = draft.isNotBlank(),
                            isSending = false,
                            onEdit = { draft = it },
                            onSend = { sends += 1 },
                            onOpenPlus = {},
                            modelTargetId = "sess-360",
                            selectedModel = selectedModel,
                            onLoadModels = { targetId ->
                                loadedModelTargets += targetId
                                Result.success(listOf(primaryModel, alternateModel))
                            },
                            onSelectModel = { selectedModel = it },
                            directoryTarget = ComposerDirectoryTarget.Session("sess-360"),
                        )
                    }
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/")
        composeRule.waitForIdle()

        val optInDir = System.getProperty("af.screenshot.dir")?.trim()?.takeIf { it.isNotEmpty() }?.let(::File)
        val renderedBytes = LinkedHashMap<Boolean, ByteArray>()

        for (isDark in listOf(false, true)) {
            darkTheme = isDark
            composeRule.waitForIdle()

            val suggestion = suggestionNode("review-pr").assertIsDisplayed().getUnclippedBoundsInRoot()
            val composer = composeRule.onNodeWithTag("composer-container").assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue(suggestion.left >= 0.dp)
            assertTrue(suggestion.right <= 360.5.dp)
            assertTrue(composer.right <= 360.5.dp)
            assertTrue(suggestion.bottom <= composer.top + 1.dp)

            composeRule.onNodeWithTag("composer-model-picker").assertIsDisplayed()
            val modelBounds = composeRule.onNodeWithText(primaryModel.label)
                .assertIsDisplayed()
                .assertIsEnabled()
                .assertHasClickAction()
                .getUnclippedBoundsInRoot()
            val micBounds = composeRule.onNodeWithTag("composer-voice-trigger")
                .assertIsDisplayed()
                .assertIsEnabled()
                .assertHasClickAction()
                .getUnclippedBoundsInRoot()
            val sendBounds = composeRule.onNodeWithTag("composer-primary-action")
                .assertIsDisplayed()
                .assertIsEnabled()
                .assertHasClickAction()
                .getUnclippedBoundsInRoot()
            assertTrue(modelBounds.left >= 0.dp)
            assertTrue(modelBounds.right <= micBounds.left)
            assertTrue(micBounds.right <= sendBounds.left)
            assertTrue(sendBounds.right <= 360.5.dp)
            assertTrue(modelBounds.bottom - modelBounds.top >= AgentFlowComponentSize.controlMd)
            assertEquals(AgentFlowComponentSize.controlMd, micBounds.right - micBounds.left)
            assertEquals(AgentFlowComponentSize.controlMd, micBounds.bottom - micBounds.top)
            assertEquals(AgentFlowComponentSize.controlMd, sendBounds.right - sendBounds.left)
            assertEquals(AgentFlowComponentSize.controlMd, sendBounds.bottom - sendBounds.top)
            assertEquals(modelBounds.top, micBounds.top)
            assertEquals(modelBounds.bottom, micBounds.bottom)
            assertEquals(micBounds.top, sendBounds.top)
            assertEquals(micBounds.bottom, sendBounds.bottom)

            val bitmap = composeRule.runOnIdle { rootView.drawToBitmap() }
            assertTrue(bitmap.width > 0 && bitmap.height > 0)

            val bytes = ByteArrayOutputStream().use { stream ->
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
                stream.toByteArray()
            }
            assertTrue(bytes.size > pngMagicHeader.size)
            assertTrue(bytes.copyOfRange(0, pngMagicHeader.size).contentEquals(pngMagicHeader))
            renderedBytes[isDark] = bytes

            if (optInDir != null) {
                optInDir.mkdirs()
                val themeName = if (isDark) "dark" else "light"
                val outFile = File(optInDir, "composer-directory-360dp-$themeName.png")
                FileOutputStream(outFile).use { it.write(bytes) }
                val decoded = requireNotNull(
                    BitmapFactory.decodeByteArray(
                        bytes,
                        0,
                        bytes.size,
                        BitmapFactory.Options().apply { inScaled = false },
                    ),
                )
                try {
                    assertEquals(bitmap.width, decoded.width)
                    assertEquals(bitmap.height, decoded.height)
                } finally {
                    decoded.recycle()
                }
            }
        }

        assertFalse(renderedBytes.getValue(false).contentEquals(renderedBytes.getValue(true)))

        composeRule.onNodeWithText(primaryModel.label).performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("모델 선택").assertIsDisplayed()
        assertTrue(loadedModelTargets.contains("sess-360"))
        composeRule.onNodeWithText(alternateModel.label).assertIsDisplayed().performClick()
        composeRule.waitForIdle()
        assertEquals(alternateModel, selectedModel)
        composeRule.onNodeWithText(alternateModel.label).assertIsDisplayed()
        suggestionNode("review-pr").assertIsDisplayed()

        composeRule.onNodeWithTag("composer-primary-action").performClick()
        composeRule.waitForIdle()
        assertEquals(1, sends)
    }

    @Test
    fun keyboardNavigationSelectsSuggestionWithoutAutoSend() {
        var draft by mutableStateOf("")
        var sends = 0
        lateinit var inputModes: InputModeManager
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { _, skills ->
            Result.success(
                if (skills) listOf("review-pr", "deploy-check") else listOf("src/Main.kt"),
            )
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                inputModes = LocalInputModeManager.current
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sends += 1 },
                        directoryTarget = ComposerDirectoryTarget.Session("sess-key"),
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/")
        composeRule.waitForIdle()

        suggestionNode("review-pr").assertIsDisplayed()
        suggestionNode("deploy-check").assertIsDisplayed()

        composeRule.runOnIdle { inputModes.requestInputMode(InputMode.Keyboard) }
        composeRule.onNodeWithTag("composer-directory-dismiss")
            .performSemanticsAction(SemanticsActions.RequestFocus)
            .assertIsFocused()
            .performKeyInput { pressKey(Key.Tab) }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("composer-directory-item-review-pr")
            .assertIsFocused()
            .performKeyInput { pressKey(Key.DirectionDown) }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("composer-directory-item-deploy-check")
            .assertIsFocused()
            .performKeyInput { pressKey(Key.Enter) }
        composeRule.waitForIdle()

        assertEquals("/skill:deploy-check ", draft)
        assertEquals(0, sends)
        suggestionNodes("review-pr").assertCountEquals(0)
        suggestionNodes("deploy-check").assertCountEquals(0)
    }

    @Test
    fun escapeFromFocusedSuggestionDismissesPanelKeepingDraftWithoutSending() {
        var draft by mutableStateOf("")
        var sends = 0
        lateinit var inputModes: InputModeManager
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { _, skills ->
            Result.success(
                if (skills) listOf("review-pr", "deploy-check") else listOf("src/Main.kt"),
            )
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                inputModes = LocalInputModeManager.current
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = { sends += 1 },
                        directoryTarget = ComposerDirectoryTarget.Session("sess-esc"),
                    )
                }
            }
        }

        val input = composeRule.onNodeWithTag("composer-input")
        input.performClick()
        input.performTextInput("/rev")
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("composer-directory-panel").assertIsDisplayed()
        suggestionNode("review-pr").assertIsDisplayed()

        composeRule.runOnIdle { inputModes.requestInputMode(InputMode.Keyboard) }
        composeRule.onNodeWithTag("composer-directory-item-review-pr")
            .performSemanticsAction(SemanticsActions.RequestFocus)
            .assertIsFocused()
            .performKeyInput { pressKey(Key.Escape) }
        composeRule.waitForIdle()

        composeRule.onAllNodesWithTag("composer-directory-panel").assertCountEquals(0)
        suggestionNodes("review-pr").assertCountEquals(0)
        assertEquals("/rev", draft)
        assertEquals(0, sends)
    }

    @Test
    fun malformedDirectoryTargetIdsNeitherReadNorShowPanel() {
        val malformedTargets = listOf(
            ComposerDirectoryTarget.Project("."),
            ComposerDirectoryTarget.Project(".."),
            ComposerDirectoryTarget.Session("a/b"),
            ComposerDirectoryTarget.Session("a?x=1"),
            ComposerDirectoryTarget.Project("a#frag"),
            ComposerDirectoryTarget.Bot("a\\b"),
            ComposerDirectoryTarget.Session("sess 1"),
            ComposerDirectoryTarget.Bot("bot\u001B1"),
            ComposerDirectoryTarget.Session("sess\u200B1"),
        )
        var draft by mutableStateOf("")
        var target by mutableStateOf<ComposerDirectoryTarget>(malformedTargets.first())
        val requests = mutableListOf<Pair<ComposerDirectoryTarget, Boolean>>()
        val source = ComposerDirectorySource(
            hostId = "host-1",
            baseUrl = "https://desk.example",
            pairedAt = 10L,
        ) { reqTarget, skills ->
            requests += reqTarget to skills
            Result.success(listOf(if (skills) "review-pr" else "src/Main.kt"))
        }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalComposerDirectory provides source) {
                    UnifiedChatComposer(
                        value = draft,
                        placeholder = "메시지를 입력하세요",
                        canSend = draft.isNotBlank(),
                        isSending = false,
                        onEdit = { draft = it },
                        onSend = {},
                        directoryTarget = target,
                    )
                }
            }
        }

        for (malformed in malformedTargets) {
            target = malformed
            for (trigger in listOf("/", "@")) {
                draft = trigger
                composeRule.waitForIdle()
                assertTrue(requests.isEmpty())
                composeRule.onAllNodesWithTag("composer-directory-panel").assertCountEquals(0)
            }
        }

        target = ComposerDirectoryTarget.Session("sess-valid")
        draft = "/"
        composeRule.waitForIdle()
        assertEquals(listOf(ComposerDirectoryTarget.Session("sess-valid") to true), requests)
        composeRule.onNodeWithTag("composer-directory-panel").assertIsDisplayed()
        suggestionNode("review-pr").assertIsDisplayed()
    }
}
