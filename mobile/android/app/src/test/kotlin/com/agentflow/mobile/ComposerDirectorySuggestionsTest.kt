package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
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
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.components.ComposerDirectorySource
import com.agentflow.mobile.ui.components.LocalComposerDirectory
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.ui.screens.BriefingScreen
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ComposerDirectorySuggestionsTest {
    @get:Rule
    val composeRule = createComposeRule()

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
}
