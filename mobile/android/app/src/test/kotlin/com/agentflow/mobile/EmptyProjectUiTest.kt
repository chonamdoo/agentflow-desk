package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.EmptyProjectOutcome
import com.agentflow.mobile.domain.repository.EmptyProjectRepository
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.AddProjectMethod
import com.agentflow.mobile.ui.screens.AddProjectMethods
import com.agentflow.mobile.ui.screens.EmptyProjectFields
import com.agentflow.mobile.ui.screens.EmptyProjectSubmit
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.EmptyProjectUiState
import com.agentflow.mobile.viewmodel.EmptyProjectViewModel
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.lang.reflect.Proxy
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

internal fun unusedWorkspace(): Workspace = Proxy.newProxyInstance(
    Workspace::class.java.classLoader,
    arrayOf<Class<*>>(Workspace::class.java),
) { _, method, _ -> error("Unexpected ${method.name}") } as Workspace

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class EmptyProjectUiTest {
    @get:Rule
    val compose = createComposeRule()

    private class Requests : EmptyProjectRepository {
        val names = mutableListOf<String>()
        val reply = CompletableDeferred<EmptyProjectOutcome>()

        override suspend fun create(host: HostProfile, name: String): EmptyProjectOutcome {
            names += name
            return reply.await()
        }
    }

    private val requests = Requests()
    private val model = EmptyProjectViewModel(requests)
    private val addedPaths = mutableListOf<String>()
    private var refreshed = 0
    private var selected by mutableStateOf<String?>(null)
    private var projects by mutableStateOf(listOf(RegisteredProject("old", "여행")))

    private fun host(id: String = "host-1", scope: MobileScope = MobileScope.MOBILE_STANDARD) = HostProfile(
        id = id,
        displayName = "Desk",
        baseUrl = "https://desk.tail9f.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = scope.wire,
        isActive = true,
        pairedAtEpochMs = 100L,
    )

    private fun showProjects(scope: MobileScope = MobileScope.MOBILE_STANDARD, online: Boolean = true) {
        val host = host(scope = scope)
        model.bind(host)
        val workspace = WorkspaceViewModel(unusedWorkspace(), DevicePrefs(RuntimeEnvironment.getApplication()))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host,
                    snapshot = DeskSnapshot(
                        serverVersion = "1", generatedAt = "", estop = EstopState(false),
                        bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
                        notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
                        projects = projects,
                    ),
                    splitProjects = false,
                    selected = selected,
                    onSelectProject = { selected = it },
                    online = online,
                    scope = host.scope,
                    workspace = workspace,
                    onRefresh = { refreshed++ },
                    onSearch = {},
                    onRequest = {},
                    onSession = { _, _ -> },
                    onEvidence = {},
                    onModels = { Result.success(emptyList()) },
                    onBack = {},
                    onOpenDrawer = {},
                    onAllWork = {},
                    onAddProjectAf = { path ->
                        addedPaths += path
                        Result.success("old")
                    },
                    emptyProject = model,
                )
            }
        }
        compose.onNodeWithText("필터 및 작업").performClick()
    }

    private fun openBlank(name: String) {
        compose.onNodeWithText("프로젝트 추가").performClick()
        compose.onNodeWithText("빈 프로젝트").performClick()
        compose.onNodeWithTag("empty-project-create").assertIsNotEnabled()
        compose.onNodeWithTag("empty-project-name").performTextInput(name)
    }

    @Test
    fun aNameAloneMakesOneProjectAndOpensIt() {
        showProjects()
        openBlank(" 봄 모집 ")
        compose.onNodeWithTag("empty-project-create").performClick()
        compose.runOnIdle { model.create() }
        compose.onNodeWithText("만드는 중…").assertIsNotEnabled()
        compose.onNodeWithTag("empty-project-create").performClick()
        compose.onNodeWithText("취소").assertIsNotEnabled()
        assertEquals(listOf("봄 모집"), requests.names)
        assertNull(selected)

        compose.runOnIdle {
            projects = projects + RegisteredProject("made", "봄 모집")
            requests.reply.complete(EmptyProjectOutcome.Created("made"))
        }

        compose.waitForIdle()
        assertEquals("made", selected)
        assertEquals(1, refreshed)
        compose.onNodeWithTag("empty-project-name").assertDoesNotExist()
        assertEquals(EmptyProjectUiState(), model.state)
    }

    @Test
    fun aRefusalKeepsTheNameShowsTheReasonAndAllowsAnotherTry() {
        showProjects()
        openBlank("봄 모집")
        compose.onNodeWithTag("empty-project-create").performClick()
        compose.runOnIdle { requests.reply.complete(EmptyProjectOutcome.Refused("같은 이름의 폴더가 이미 있어요.")) }

        compose.onNodeWithText("같은 이름의 폴더가 이미 있어요.", substring = true).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("empty-project-name").assertTextContains("봄 모집")
        compose.onNodeWithTag("empty-project-create").assertIsEnabled()
        assertNull(selected)

        compose.onNodeWithTag("empty-project-name").performTextInput(" 2")
        compose.onNodeWithTag("empty-project-refused").assertDoesNotExist()
    }

    @Test
    fun anUnknownResultIsNotSentAgainAndLeadsBackToTheList() {
        showProjects()
        openBlank("봄 모집")
        compose.onNodeWithTag("empty-project-create").performClick()
        compose.runOnIdle { requests.reply.complete(EmptyProjectOutcome.Unconfirmed(null)) }

        compose.onNodeWithTag("empty-project-unconfirmed").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("empty-project-create").assertIsNotEnabled()
        compose.runOnIdle { model.create() }
        compose.onNodeWithTag("empty-project-check-list").performScrollTo().performClick()

        compose.onNodeWithTag("empty-project-name").assertDoesNotExist()
        compose.onNode(hasSetTextAction() and hasText("봄 모집")).assertExists()
        compose.onNodeWithTag("project-old").assertDoesNotExist()
        assertEquals(1, refreshed)
        assertEquals(listOf("봄 모집"), requests.names)
    }

    @Test
    fun theFolderMethodStaysFirstAndWorksAsBefore() {
        showProjects()
        compose.onNodeWithText("프로젝트 추가").performClick()
        compose.onNodeWithTag("empty-project-name").assertDoesNotExist()
        compose.onNode(hasSetTextAction() and hasText("프로젝트 이름")).performTextInput("앱")
        compose.onNode(hasSetTextAction() and hasText("연결된 컴퓨터의 폴더 절대 경로")).performTextInput("/work/app")
        compose.onNodeWithText("추가").performClick()

        compose.waitForIdle()
        assertEquals(listOf("/work/app"), addedPaths)
        assertEquals("old", selected)
        assertEquals(emptyList<String>(), requests.names)
    }

    @Test
    fun aReadonlyPhoneKeepsTheButtonAndLearnsWhy() {
        showProjects(MobileScope.MOBILE_READONLY)
        compose.onNodeWithText("프로젝트 추가").assertIsNotEnabled()
        compose.onNodeWithTag("add-project-blocked").assertTextContains("보기 전용", substring = true)
    }

    @Test
    fun anOfflinePhoneKeepsTheButtonAndLearnsWhy() {
        showProjects(online = false)
        compose.onNodeWithText("프로젝트 추가").assertIsNotEnabled()
        compose.onNodeWithTag("add-project-blocked").assertTextContains("연결하지 못했어요", substring = true)
    }

    @Test
    fun aReplyFromThePreviousComputerIsIgnored() {
        showProjects()
        openBlank("봄 모집")
        compose.onNodeWithTag("empty-project-create").performClick()
        compose.runOnIdle {
            model.bind(host(id = "host-2"))
            requests.reply.complete(EmptyProjectOutcome.Created("made"))
        }

        compose.waitForIdle()
        assertNull(selected)
        assertEquals(EmptyProjectUiState(), model.state)
    }

    @Test
    fun everythingFitsANarrowPhoneWithDoubleSizeText() {
        val state = EmptyProjectUiState(name = "봄 모집", problem = EmptyProjectOutcome.Unconfirmed("컴퓨터가 늦게 답했어요."))
        compose.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale = 2f)) {
                AgentFlowTheme(darkTheme = false) {
                    Column(Modifier.width(232.dp).verticalScroll(rememberScrollState())) {
                        AddProjectMethods(AddProjectMethod.BLANK, enabled = true, blockedReason = "보기 전용이에요.") {}
                        EmptyProjectFields(state, onEdit = {}, onCheckList = {})
                        EmptyProjectSubmit(state, writable = true, onCreate = {})
                    }
                }
            }
        }
        val smallest = with(compose.density) { 48.dp.toPx() } - 1f
        for (label in listOf("컴퓨터의 폴더", "빈 프로젝트", "목록 새로 읽기", "만들기")) {
            val height = compose.onNodeWithText(label).performScrollTo().fetchSemanticsNode().touchBoundsInRoot.height
            assertTrue("$label $height", height >= smallest)
        }
        for (label in listOf("컴퓨터의 폴더", "빈 프로젝트", "만들어졌는지 확인하지 못했어요", "목록 새로 읽기", "만들기")) {
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(label, useUnmergedTree = true).fetchSemanticsNode()
                .config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
            assertFalse(label, layouts.single().hasVisualOverflow)
        }
    }
}
