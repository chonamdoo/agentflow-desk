package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraLayoutFoldState
import com.agentflow.mobile.core.designsystem.components.nara.NaraLayoutFoldState
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionGithubIssueSummary
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionGithubPrSummary
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.HostLocalServerDto
import com.agentflow.mobile.ui.captureOverviewMirrorReturnTarget
import com.agentflow.mobile.ui.components.HostResourcesSheetBody
import com.agentflow.mobile.ui.components.HostResourcesUiState
import com.agentflow.mobile.ui.components.OverviewHostSwitcherSheet
import com.agentflow.mobile.ui.components.SessionArtifactsSheet
import com.agentflow.mobile.ui.components.SessionFlowSheet
import com.agentflow.mobile.ui.components.SessionOverviewBindings
import com.agentflow.mobile.ui.components.computeBitmapSampleSize
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.ui.shouldReopenOverviewAfterMirrorClose
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w412dp-h915dp-xhdpi")
class SessionOverviewUiTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun wiresAllEightOverviewActionsAndPreservesMobileOnlyServers() {
        val clicks = mutableListOf<String>()
        val openedUrls = mutableListOf<String>()
        val data = SessionOverviewData(
            sessionId = "s-1",
            flow = SessionFlowSnapshot(
                listOf(
                    SessionFlowStep("계획", "봇", SessionFlowStepState.DONE),
                    SessionFlowStep("구현", "봇", SessionFlowStepState.RUNNING),
                ),
            ),
            artifacts = listOf(
                SessionArtifactSummary(id = "a1", kind = "file", name = "report.md", sizeBytes = 2048L),
                SessionArtifactSummary(id = "a2", kind = "image", name = "shot.png", sizeBytes = 4096L),
            ),
            github = SessionGithubLinks(
                issue = SessionGithubIssueSummary(number = 10, url = "https://github.com/o/r/issues/10", title = "Issue"),
                pr = SessionGithubPrSummary(number = 20, url = "https://github.com/o/r/pull/20", title = "PR"),
            ),
            diff = SessionDiffSummary(additions = 42, deletions = 17, fileCount = 2),
        )
        val workItems = listOf(
            SessionWorkItem(id = "w1", sessionId = "s-1", title = "one", status = SessionWorkItemStatus.VERIFIED_DONE),
            SessionWorkItem(id = "w2", sessionId = "s-1", title = "two", status = SessionWorkItemStatus.VERIFIED_DONE),
            SessionWorkItem(id = "w3", sessionId = "s-1", title = "three", status = SessionWorkItemStatus.VERIFIED_DONE),
            SessionWorkItem(id = "w4", sessionId = "s-1", title = "four", status = SessionWorkItemStatus.OPEN),
        )
        val servers = listOf(
            HostLocalServerDto(5173, "localhost", "http://localhost:5173", "웹 서버", "project", "proj-a"),
            HostLocalServerDto(4226, "localhost", "http://localhost:4226", "internal-agent", "agent"),
            HostLocalServerDto(3000, "localhost", "http://localhost:3000", "host-daemon", "host"),
        )
        val overview = SessionOverviewBindings(
            data = data,
            workItems = workItems,
            liveSurfaceDeviceName = "Pixel 10",
            onSwitchHost = { clicks += "switch-host" },
            onOpenServerUrl = { openedUrls += it },
            onOpenFlowDetail = { clicks += "flow-detail" },
            onOpenArtifacts = { clicks += "artifacts" },
            onOpenWorkItems = { clicks += "work-items" },
            onOpenDiff = { clicks += "diff" },
            onOpenGithub = { clicks += "github" },
            onOpenLiveSurface = { clicks += "live-surface" },
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                HostResourcesSheetBody(
                    state = HostResourcesUiState(servers = servers, serversLoaded = true),
                    currentProjectId = "proj-a",
                    executionHost = "원격 · desk",
                    overview = overview,
                )
            }
        }

        compose.onNodeWithTag("host-execution-host").performScrollTo().performClick()
        compose.onAllNodesWithTag("host-server-row").assertCountEquals(1)
        compose.onNode(hasTestTag("host-server-row") and hasText("localhost:5173"))
            .performScrollTo()
            .performClick()
        compose.onNodeWithTag("overview-flow-section").assertIsDisplayed()
        compose.onNodeWithTag("overview-flow-detail").performScrollTo().performClick()
        compose.onNodeWithTag("overview-artifacts-row").performScrollTo().performClick()
        compose.onNodeWithTag("overview-work-items-row").performScrollTo().performClick()
        compose.onNodeWithTag("overview-diff-row").performScrollTo().performClick()
        compose.onNodeWithTag("overview-github-row").performScrollTo().performClick()
        compose.onNodeWithTag("overview-live-surface-row").performScrollTo().performClick()

        compose.onNodeWithText("3/4").assertIsDisplayed()
        compose.onNodeWithText("+42 −17").assertIsDisplayed()
        compose.onNodeWithText("Pixel 10").assertIsDisplayed()
        assertEquals(listOf("http://localhost:5173"), openedUrls)
        assertEquals(
            listOf("switch-host", "flow-detail", "artifacts", "work-items", "diff", "github", "live-surface"),
            clicks,
        )
    }

    @Test
    fun hidesFlowSectionWhenFewerThanTwoSteps() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                HostResourcesSheetBody(
                    state = HostResourcesUiState(),
                    currentProjectId = null,
                    overview = SessionOverviewBindings(
                        data = SessionOverviewData(
                            flow = SessionFlowSnapshot(
                                listOf(SessionFlowStep("단일", "봇", SessionFlowStepState.RUNNING)),
                            ),
                        ),
                    ),
                )
            }
        }
        compose.onAllNodesWithTag("overview-flow-section").assertCountEquals(0)
        compose.onAllNodesWithTag("nara-part-flow").assertCountEquals(0)
    }

    @Test
    fun artifactsSheetBlocksExecutableFileEvenWhenServerFlagIsFalseAndRendersPreview() {
        val opened = mutableListOf<String>()
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    SessionArtifactsSheet(
                        artifacts = listOf(
                            SessionArtifactSummary(id = "a1", kind = "file", name = "notes.md", mediaType = "text/markdown", sizeBytes = 1024L, isExecutable = false),
                            SessionArtifactSummary(id = "a2", kind = "file", name = "deploy.sh", sizeBytes = 512L, isExecutable = false),
                        ),
                        onDismiss = {},
                        onOpenArtifact = { opened += it.id },
                        preview = SessionArtifactPreview(
                            artifactId = "a1",
                            name = "notes.md",
                            mediaType = "text/markdown",
                            textContent = "미리보기 본문",
                        ),
                    )
                }
            }
        }
        compose.onNodeWithText("미리보기 본문").performScrollTo().assertIsDisplayed()
        compose.onNode(hasText("notes.md") and hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)
        compose.onNode(hasText("deploy.sh") and hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(listOf("a1"), opened)
        compose.onNodeWithText("실행 파일은 바로 열 수 없어요").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("deploy.sh 파일은 보안상 휴대폰에서 바로 실행하지 않아요.", substring = true).assertIsDisplayed()
    }

    @Test
    fun flowSheetShowsEmptyRowWhenStepsDropBelowTwo() {
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    SessionFlowSheet(
                        steps = listOf(SessionFlowStep("단일", "봇", SessionFlowStepState.RUNNING)),
                        onDismiss = {},
                    )
                }
            }
        }
        compose.onNodeWithTag("overview-flow-empty").assertIsDisplayed()
    }

    @Test
    fun hostSwitcherDoesNotDismissOrSwitchWhileBusy() {
        var dismissed = false
        val switched = mutableListOf<String>()
        val controller = NaraSheetController()
        val hostA = HostProfile(
            id = "h1",
            displayName = "Mac A",
            baseUrl = "https://a.example",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        val hostB = HostProfile(
            id = "h2",
            displayName = "Mac B",
            baseUrl = "https://b.example",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = false,
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(controller = controller) {
                    OverviewHostSwitcherSheet(
                        profiles = listOf(hostA, hostB),
                        activeHostId = "h1",
                        isBusy = true,
                        onSwitchHost = { switched += it },
                        onManageConnections = {},
                        onDismiss = { dismissed = true },
                    )
                }
            }
        }
        compose.onNodeWithTag("overview-host-option-h2").performScrollTo().performClick()
        compose.waitForIdle()
        assertEquals(false, dismissed)
        assertEquals(emptyList<String>(), switched)
    }

    @Test
    fun computeBitmapSampleSizeUsesCeilingDivision() {
        assertEquals(1, computeBitmapSampleSize(1600, 1000))
        assertEquals(2, computeBitmapSampleSize(1601, 1000))
        assertEquals(2, computeBitmapSampleSize(3200, 2400))
        assertEquals(4, computeBitmapSampleSize(3201, 2400))
        assertEquals(4, computeBitmapSampleSize(1000, 3201))
        assertEquals(1, computeBitmapSampleSize(0, 0))
    }

    @Test
    fun phoneShowsOverviewToggleInTopBarAndDisablesWhenOffline() {
        var opened = 0
        var offline by mutableStateOf(false)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                ProjectSessionScreen(
                    state = ProjectSessionUiState(
                        sessionId = "s-1",
                        session = ProjectSessionSummary(
                            sessionId = "s-1",
                            projectId = "p-1",
                            title = "배포 대화",
                            status = "running",
                        ),
                    ),
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    isOffline = offline,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    hostResourcesState = HostResourcesUiState(offline = offline),
                    onOpenHostResourcesSheet = { opened += 1 },
                )
            }
        }
        compose.onNodeWithContentDescription("한눈에 보기").assertIsDisplayed().assertIsEnabled().performClick()
        assertEquals(1, opened)
        compose.runOnIdle { offline = true }
        compose.onNodeWithContentDescription("한눈에 보기").assertIsNotEnabled()
    }

    @Test
    fun wideLayoutOmitsDuplicateOverviewToggleFromSessionHead() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(
                    LocalNaraLayoutFoldState provides NaraLayoutFoldState.initial(1440, 900),
                ) {
                    ProjectSessionScreen(
                        state = ProjectSessionUiState(
                            sessionId = "s-1",
                            session = ProjectSessionSummary(
                                sessionId = "s-1",
                                projectId = "p-1",
                                title = "배포 대화",
                                status = "running",
                            ),
                        ),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        onOpenHostResourcesSheet = {},
                    )
                }
            }
        }
        compose.onAllNodesWithContentDescription("한눈에 보기").assertCountEquals(0)
    }

    @Test
    fun mirrorReturnTargetReopensOverviewOnlyForMatchingOnlineSheetSession() {
        assertNull(captureOverviewMirrorReturnTarget(sheetOpen = false, hostKey = "h1", sessionId = "s1", offline = false))
        assertNull(captureOverviewMirrorReturnTarget(sheetOpen = true, hostKey = "h1", sessionId = "s1", offline = true))
        assertNull(captureOverviewMirrorReturnTarget(sheetOpen = true, hostKey = null, sessionId = "s1", offline = false))
        assertNull(captureOverviewMirrorReturnTarget(sheetOpen = true, hostKey = "h1", sessionId = "", offline = false))

        val saved = captureOverviewMirrorReturnTarget(sheetOpen = true, hostKey = "h1", sessionId = "s1", offline = false)
        assertTrue(shouldReopenOverviewAfterMirrorClose(saved, "h1", "s1", offline = false, hostResourcesOffline = false))
        assertFalse(shouldReopenOverviewAfterMirrorClose(saved, "h2", "s1", offline = false, hostResourcesOffline = false))
        assertFalse(shouldReopenOverviewAfterMirrorClose(saved, "h1", "s2", offline = false, hostResourcesOffline = false))
        assertFalse(shouldReopenOverviewAfterMirrorClose(saved, "h1", "s1", offline = true, hostResourcesOffline = false))
        assertFalse(shouldReopenOverviewAfterMirrorClose(saved, "h1", "s1", offline = false, hostResourcesOffline = true))
        assertFalse(shouldReopenOverviewAfterMirrorClose(null, "h1", "s1", offline = false, hostResourcesOffline = false))
    }
}
