package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.ChatAttachmentUploadDto
import com.agentflow.mobile.core.network.dto.RoomReplyTargetDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import java.io.IOException
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class RoomOutboxTest {
    @get:Rule val folder = TemporaryFolder()
    private val profile = requireNotNull(FakeHostRepository().activeProfile.value)
    private val scope = "a".repeat(64)
    private fun key(token: String) = RoomDeliveryKey(profile, ActiveHostEndpoint(profile.baseUrl, token), "r", scope)
    private fun outbox() = RoomOutbox(folder.root, NetworkModule.provideJson())

    @Test
    fun pendingReadableDuringPostAndRefusedRetryIsNotOfferedAgain() = runTest {
        val key = key("device")
        val store = outbox()
        val request = SendRoomMessageRequestDto(clientMessageId = "first", roomSendScope = scope, content = "draft")
        val interrupted = runCatching {
            store.deliver(key, request, null) {
                val current = requireNotNull(store.pending(key))
                assertEquals("first", current.id)
                assertTrue(runCatching { store.discard(key, current) }.isFailure)
                throw IOException("lost")
            }
        }.exceptionOrNull() as RoomDeliveryDeferred
        val conflict = runCatching {
            store.deliver(key, null, interrupted.pending) { throw RoomPostRefused("전송 번호 충돌") }
        }.exceptionOrNull() as RoomDeliveryDeferred
        assertEquals("전송 번호 충돌", conflict.message)
        val restarted = outbox()
        val refused = requireNotNull(restarted.pending(key))
        assertEquals(conflict.pending, refused)
        assertFalse(refused.canRetry)
        assertTrue(runCatching { restarted.deliver(key, null, interrupted.pending) { RoomSendResult() } }.isFailure)
        restarted.discard(key, refused)
        assertNull(restarted.pending(key))
    }

    @Test
    fun lostReplySurvivesRestartAndCannotBeReplayedUnderAnotherToken() = runTest {
        val key = key("first")
        for (mode in RoomSendMode.entries) {
            val request = SendRoomMessageRequestDto(
                clientMessageId = mode.wire,
                roomSendScope = scope,
                content = "private-draft",
                turnSeq = 13,
                attachments = listOf(ChatAttachmentUploadDto("file.txt", "text/plain", "YWJj")),
                sendMode = mode.wire,
                deepDrill = true,
                replyTarget = RoomReplyTargetDto("bot", "editor"),
            )
            val error = runCatching { outbox().deliver(key, request, null) { throw IOException("response lost") } }.exceptionOrNull()
            val pending = (error as RoomDeliveryDeferred).pending
            val file = folder.root.resolve(key.context.slot)
            assertFalse(file.readText().contains(request.content))
            val restarted = outbox()
            assertNull(restarted.pending(this@RoomOutboxTest.key("second")))
            assertEquals(pending, restarted.pending(key))
            restarted.deliver(key, null, pending) {
                assertEquals(request, it)
                RoomSendResult()
            }
            assertNull(restarted.pending(key))
            file.writeBytes(byteArrayOf(1))
            val broken = requireNotNull(restarted.pending(key))
            assertFalse(broken.canRetry)
            assertTrue(runCatching { restarted.discard(key, pending) }.isFailure)
            assertEquals(broken, restarted.pending(key))
            restarted.discard(key, broken)
            assertFalse(file.exists())
        }
    }
}
