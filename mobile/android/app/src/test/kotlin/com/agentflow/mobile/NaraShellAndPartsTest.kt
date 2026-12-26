package com.agentflow.mobile

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowTabBar
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraFormToggleRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraInput
import com.agentflow.mobile.core.designsystem.components.nara.NaraInputActionMode
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraPartId
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraShell
import com.agentflow.mobile.core.designsystem.components.nara.NaraStop
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.components.nara.resolveNaraInputAction
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.SavedConversationRef
import com.agentflow.mobile.navigation.isWithinPhoneDepthLimit
import com.agentflow.mobile.navigation.resolveStartupDestination
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import kotlinx.collections.immutable.persistentListOf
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
class NaraShellAndPartsTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun allTwentyOneNaraPartsAreRegisteredAndDepthLimitMatchesContract() {
        val wires = NaraPartId.entries.map { it.wire }.toSet()
        assertEquals(21, wires.size)
        assertEquals(
            setOf(
                "shell", "head", "dock", "sheet", "msg", "input", "ask",
                "run", "flow", "out", "note", "row", "view", "sift",
                "sent", "hist", "num", "cal", "pick", "form", "stop",
            ),
            wires,
        )
        assertTrue(isWithinPhoneDepthLimit(listOf(AppDestination.Home, AppDestination.Projects(), AppDestination.ProjectSession("s1"))))
        assertFalse(
            isWithinPhoneDepthLimit(
                listOf(AppDestination.Home, AppDestination.Projects(), AppDestination.ProjectSession("s1"), AppDestination.Settings()),
            ),
        )
    }

    @Test
    fun sheetControllerBlocksNestedSheetButAllowsOneConfirmationAlert() {
        val controller = NaraSheetController()
        var confirmed = false
        assertTrue(controller.openSheet("picker"))
        assertFalse(controller.openSheet("second"))
        assertEquals("picker", controller.activeSheetId)
        assertTrue(
            controller.openAlert(
                NaraAlertSpec(
                    title = "확인",
                    body = "진행할까요?",
                    confirmLabel = "확인",
                    cancelLabel = "취소",
                    onConfirm = { confirmed = true },
                ),
            ),
        )
        assertFalse(controller.openAlert(NaraAlertSpec("중복", "막힘", "예", onConfirm = {})))
        assertTrue(controller.handleBack())
        assertEquals("picker", controller.activeSheetId)
        assertFalse(confirmed)
        assertTrue(controller.handleBack())
        assertFalse(controller.hasActiveSheet)
        assertFalse(controller.handleBack())
    }

    @Test
    fun startupDestinationFollowsLastConversationFallbackAndSkipsArchivedSessions() {
        val s1Archived = ProjectSessionSummary("s1", "p1", "보관됨", "archived", updatedAtEpochMs = 500)
        val s2SameProject = ProjectSessionSummary("s2", "p1", "같은 프로젝트 최신", "idle", updatedAtEpochMs = 200)
        val s3OtherProject = ProjectSessionSummary("s3", "p2", "다른 프로젝트 최신", "idle", updatedAtEpochMs = 400)
        val projects = listOf(
            RegisteredProject("p1", "알파", sessions = persistentListOf(s1Archived, s2SameProject)),
            RegisteredProject("p2", "베타", sessions = persistentListOf(s3OtherProject)),
        )
        assertEquals(
            AppDestination.ProjectSession("s2", "알파"),
            resolveStartupDestination(projects, SavedConversationRef("p1", "s1")),
        )
        assertEquals(
            AppDestination.ProjectSession("s3", "베타"),
            resolveStartupDestination(projects, SavedConversationRef("missing", "s9")),
        )
        assertEquals(
            AppDestination.Home,
            resolveStartupDestination(emptyList(), SavedConversationRef("p1", "s1")),
        )
    }

    @Test
    fun unifiedInputSwitchesBetweenStopAndSendAndOfflineLocksActions() {
        assertEquals(NaraInputActionMode.STOP, resolveNaraInputAction("", hasAttachments = false, isRunning = true, enabled = true))
        assertEquals(NaraInputActionMode.SEND_ENABLED, resolveNaraInputAction("추가 지시", hasAttachments = false, isRunning = true, enabled = true))
        assertEquals(NaraInputActionMode.SEND_ENABLED, resolveNaraInputAction("", hasAttachments = true, isRunning = true, enabled = true))
        assertEquals(NaraInputActionMode.SEND_DISABLED, resolveNaraInputAction("작성 중", hasAttachments = false, isRunning = false, enabled = false))
    }

    @Test
    fun reconnectionNoteUsesApprovedCopyAndInvokesReconnect() {
        var reconnectClicks = 0
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column {
                    NaraReconnectionNote(draftCleared = true, onReconnect = { reconnectClicks++ })
                    NaraReconnectionNote(draftCleared = false, onReconnect = { reconnectClicks++ })
                }
            }
        }
        compose.onNodeWithText(NaraReconnectionCopy.COMPOSER_CLEARED).assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        compose.onAllNodesWithText(NaraReconnectionCopy.ACTION_RECONNECT)[0].performClick()
        assertEquals(1, reconnectClicks)
    }

    @Test
    fun phoneLockFormHidesSaveActionAndGlobalStopRequiresConfirmation() {
        var globalStopped = false
        val controller = NaraSheetController()
        compose.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProvideNaraSheetHost(controller) {
                    Column {
                        NaraForm(readOnlyOnPhone = true, saveLabel = "저장", onSave = {}) {
                            NaraFormToggleRow(label = "자동 실행", checked = true, onCheckedChange = {}, lockedOnPhone = true)
                        }
                        NaraStop(label = "모두 멈추기", isGlobalStop = true, onStop = { globalStopped = true })
                    }
                }
            }
        }
        compose.onNodeWithText(NaraPhoneLock.DESKTOP_ONLY_NOTICE).assertIsDisplayed()
        compose.onAllNodesWithText("저장").fetchSemanticsNodes().let { assertTrue(it.isEmpty()) }
        compose.onNodeWithText("모두 멈추기").performClick()
        assertFalse(globalStopped)
        compose.onNodeWithText("멈추기").assertIsDisplayed().performClick()
        assertTrue(globalStopped)
    }

    @Test
    fun shellAndPartsMaintainTouchTargetsWithoutClippingAt360dp() = verifyWidthGeometry(360)

    @Test
    @Config(sdk = [34], qualifiers = "w412dp-h915dp-xhdpi")
    fun shellAndPartsMaintainTouchTargetsWithoutClippingAt412dp() = verifyWidthGeometry(412)

    private fun verifyWidthGeometry(widthDp: Int) {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                var text by remember { mutableStateOf("") }
                NaraShell(
                    modifier = Modifier.width(widthDp.dp),
                    header = { NaraHead(title = "프로젝트 대화", subtitle = "연결됨", onBack = {}) },
                    bottomBar = {
                        AgentFlowTabBar(
                            tabs = buildTopLevelTabSpecs(pendingConfirmCount = 2),
                            selectedIndex = 0,
                            onSelect = {},
                        )
                    },
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        NaraRow(
                            title = "긴 프로젝트 대화 제목이 잘리지 않고 정렬되는지 확인",
                            subtitle = "방금 전",
                            trailing = "2",
                            trailingIsWaitingCount = true,
                            state = NaraLoadState.WAITING,
                            onClick = {},
                        )
                        NaraInput(
                            value = text,
                            onValueChange = { text = it },
                            placeholder = "메시지 또는 작업을 입력하세요…",
                            isRunning = true,
                            onSend = {},
                            onStop = {},
                        )
                    }
                }
            }
        }
        val head = compose.onNodeWithTag("nara-part-head").getUnclippedBoundsInRoot()
        val row = compose.onNodeWithTag("nara-part-row").getUnclippedBoundsInRoot()
        val inputAction = compose.onNodeWithTag("nara-input-action").getUnclippedBoundsInRoot()
        assertTrue("head >= 48dp", (head.bottom - head.top).value >= 48f)
        assertTrue("row with subtitle >= 56dp", (row.bottom - row.top).value >= 56f)
        assertTrue("input action >= 44dp", (inputAction.bottom - inputAction.top).value >= 44f)
        assertTrue("head fits width", head.right.value <= widthDp + 0.5f)
        assertTrue("row fits width", row.right.value <= widthDp + 0.5f)
        assertTrue("input fits width", inputAction.right.value <= widthDp + 0.5f)
        compose.onNodeWithText("대화").assertIsDisplayed()
        compose.onNodeWithText("확인").assertIsDisplayed()
        compose.onNodeWithText("프로젝트").assertIsDisplayed()
    }
}
