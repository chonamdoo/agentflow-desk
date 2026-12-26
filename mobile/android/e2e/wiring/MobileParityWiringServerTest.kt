package com.agentflow.mobile.e2e

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.domain.repository.HeldExecutionState
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import com.agentflow.mobile.ui.components.CompactionPolicyUiAction
import com.agentflow.mobile.ui.components.ComposerContextButton
import com.agentflow.mobile.ui.components.ComposerUsageSource
import com.agentflow.mobile.ui.components.LocalCompactionPolicyAction
import com.agentflow.mobile.viewmodel.RoomThreadViewModel
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import java.io.File
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1000dp-xhdpi")
class MobileParityWiringServerTest : WiringServerCase() {

    private fun createLocalProjectAndSession(slug: String): Pair<String, String> {
        val workDir = File(root, slug).apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"$slug","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"$slug"}""",
        ).text("sessionId")
        return projectId to sessionId
    }

    @Test
    fun compactionPolicySaveRefreshesUsageSheetAndExportAndGlobalApprovalsWorkAgainstRealServer() {
        val (projectId, sessionId) = createLocalProjectAndSession("parity-compaction")
        val standard = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonly = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val readonlyServerBypass = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)

        val readonlyErr = runBlocking {
            readonly.parity.updateCompactionPolicy(readonly.host, sessionId, "custom", 68)
        }.exceptionOrNull() as ParityFailureException
        assertEquals("readonly_forbidden", readonlyErr.code)

        val readonlyTellPmClientErr = runBlocking {
            readonly.parity.tellPm(readonly.host, projectId, "읽기전용 PM 전달")
        }.exceptionOrNull() as ParityFailureException
        assertEquals("readonly_forbidden", readonlyTellPmClientErr.code)
        assertEquals(403, readonlyTellPmClientErr.httpStatus)

        val readonlyTellPmServerErr = runBlocking {
            readonlyServerBypass.parity.tellPm(readonlyServerBypass.host, projectId, "읽기전용 서버 PM 전달")
        }.exceptionOrNull() as ParityFailureException
        assertEquals(403, readonlyTellPmServerErr.httpStatus)
        assertFalse(readonlyTellPmServerErr.code == "readonly_forbidden")

        val vm = SessionParityViewModel(standard.parity)
        vm.bind(standard.host, sessionId)
        val usageSource = ComposerUsageSource(
            hostId = standard.host.id,
            baseUrl = standard.host.baseUrl,
            pairedAt = standard.host.pairedAtEpochMs,
            read = { id -> standard.usage.sessionUsage(standard.host, id) },
        )
        val sheetController = NaraSheetController()

        compose.setContent {
            val parityState by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost(sheetController) {
                    CompositionLocalProvider(
                        LocalCompactionPolicyAction provides CompactionPolicyUiAction(
                            canEdit = true,
                            blockedReason = null,
                            isSaving = parityState.savingCompactionPolicy,
                            noticeMessage = parityState.compactionPolicyNotice,
                            errorMessage = parityState.compactionPolicyError,
                            revision = parityState.compactionPolicyRevision,
                            onSave = { mode, threshold -> vm.saveCompactionPolicy(mode, threshold) },
                        ),
                    ) {
                        ComposerContextButton(
                            source = usageSource,
                            id = sessionId,
                            busy = false,
                        )
                    }
                }
            }
        }

        await {
            runCatching {
                compose.onNodeWithTag("composer-usage").assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        compose.onNodeWithTag("composer-usage").performClick()
        compose.waitForIdle()

        vm.saveCompactionPolicy("custom", 68)
        await { vm.state.value.compactionPolicyRevision == 1L && !vm.state.value.savingCompactionPolicy }
        assertNull(vm.state.value.compactionPolicyError)

        val reloadedUsage = runBlocking { standard.usage.sessionUsage(standard.host, sessionId).getOrThrow() }
        assertEquals(68, reloadedUsage.compaction?.thresholdPercent)
        await {
            runCatching {
                compose.onNodeWithText("68%", substring = true).assertIsDisplayed()
                true
            }.getOrDefault(false)
        }

        val copyGate = CompletableDeferred<Unit>()
        var exportedRaw: String? = null
        vm.exportSessionJson { raw ->
            exportedRaw = raw
            copyGate.await()
        }
        await { exportedRaw != null }
        assertNull(vm.state.value.answerMenuNotice)
        copyGate.complete(Unit)
        await { vm.state.value.answerMenuNotice == "대화 JSON을 복사했어요." && !vm.state.value.exportingSession }
        val exportedObj = json.parseToJsonElement(requireNotNull(exportedRaw)).jsonObject
        assertTrue(exportedObj.isNotEmpty())

        val globalApprovals = runBlocking { standard.parity.listAllToolApprovals(standard.host, "pending").getOrThrow() }
        assertTrue(globalApprovals.isEmpty())
    }

    @Test
    fun sideChatAndRoomDeliveryStatusGuardWorkAgainstRealServer() {
        val (_, parentId) = createLocalProjectAndSession("parity-side-chat")
        val standard = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val readonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_READONLY.wire)

        val readonlySideChat = runBlocking { readonly.sessions.createSideChat(parentId, "읽기전용 질문") }
        assertTrue(readonlySideChat.isFailure)

        val child = runBlocking { standard.sessions.createSideChat(parentId, "실서버 곁가지 질문").getOrThrow() }
        assertEquals(parentId, child.parentSessionId)
        assertEquals("side_chat", child.forkKind)
        assertTrue(child.isSideChat)
        assertEquals("0", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='$parentId';"))
        assertEquals("1", sqlite("SELECT COUNT(*) FROM turns WHERE session_id='${child.sessionId}';"))
        assertTrue(runBlocking { standard.sessions.createSideChat(child.sessionId, "중첩 금지") }.isFailure)

        val botA = call(
            "POST",
            "/api/bots",
            """{"slug":"parity-bot-a","displayName":"Bot A","kind":"specialist","role":"ops","autonomyLevel":1}""",
        ).let { (it["bot"]?.jsonObject ?: it).text("botId") }
        val botB = call(
            "POST",
            "/api/bots",
            """{"slug":"parity-bot-b","displayName":"Bot B","kind":"specialist","role":"ops","autonomyLevel":1}""",
        ).let { (it["bot"]?.jsonObject ?: it).text("botId") }

        val room = runBlocking { standard.rooms.createRoom("Parity Room", listOf(botA, botB)).getOrThrow() }
        val thread = runBlocking { standard.rooms.openThread(room.roomId).getOrThrow() }
        val ctx = requireNotNull(thread.context)

        val renamed = runBlocking {
            standard.rooms.updateRoom(roomId = room.roomId, name = "Parity Room v2", turnSeq = thread.room.turnSeq).getOrThrow()
        }
        assertEquals("Parity Room v2", renamed.name)

        val unknownState = runBlocking { standard.rooms.checkHeldExecution(ctx, "cid-never-sent", null).getOrThrow() }
        assertEquals(HeldExecutionState.Unknown, unknownState)

        val messagesBefore = runBlocking { standard.rooms.openThread(room.roomId).getOrThrow() }.room.messages.size
        val retryErr = runBlocking {
            standard.rooms.retry(ctx, PendingRoomDelivery("cid-never-sent"))
        }.exceptionOrNull()
        assertTrue(retryErr is RoomDeliveryDeferred)
        assertNull((retryErr as RoomDeliveryDeferred).resumableToken)
        assertFalse(retryErr.message.isNullOrBlank())
        assertEquals(
            messagesBefore,
            runBlocking { standard.rooms.openThread(room.roomId).getOrThrow() }.room.messages.size,
        )

        val roomVm = RoomThreadViewModel(standard.rooms)
        try {
            roomVm.openRoom(room.roomId)
            await { roomVm.state.value.room?.roomId == room.roomId && !roomVm.state.value.isLoading }
            assertFalse(roomVm.state.value.isConnectionLost)

            val deskProcess = desks.first().process
            deskProcess.destroy()
            assertTrue(deskProcess.waitFor(10, TimeUnit.SECONDS))

            roomVm.refresh()
            await { roomVm.state.value.isConnectionLost && !roomVm.state.value.isLoading }
            assertTrue(roomVm.state.value.isConnectionLost)

            restartDesk()
            roomVm.refresh()
            await { !roomVm.state.value.isConnectionLost && !roomVm.state.value.isLoading }
            assertFalse(roomVm.state.value.isConnectionLost)
            assertEquals(room.roomId, roomVm.state.value.room?.roomId)
        } finally {
            roomVm.resetConnection()
        }
    }
}
