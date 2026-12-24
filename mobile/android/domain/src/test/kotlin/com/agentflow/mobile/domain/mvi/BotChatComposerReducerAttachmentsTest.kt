package com.agentflow.mobile.domain.mvi

import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BotChatComposerReducerAttachmentsTest {

    private fun sampleAttachment(id: String, sizeBytes: Long = 1024L) = ChatAttachmentDraft(
        id = id,
        name = "$id.png",
        mimeType = "image/png",
        dataBase64 = "iVBORw0KGgo=",
        sizeBytes = sizeBytes,
    )

    @Test
    fun enforcesAttachmentCountAndTotalSizeCapsAndClearsOnSent() {
        val model = ChatModelOption(
            accountId = "host:claude",
            provider = "claude",
            model = "claude-sonnet-4-6",
            label = "Claude",
        )
        var state = BotChatComposerState(input = "버그 확인", selectedModel = model)

        repeat(4) { idx ->
            state = BotChatComposerReducer.addAttachment(state, sampleAttachment("a$idx", 1024L))
        }
        assertEquals(4, state.attachments.size)
        assertNull(state.errorMessage)

        val rejectedCount = BotChatComposerReducer.addAttachment(state, sampleAttachment("a4", 1024L))
        assertEquals(4, rejectedCount.attachments.size)
        assertNotNull(rejectedCount.errorMessage)

        val removed = BotChatComposerReducer.removeAttachment(state, "a1")
        assertEquals(3, removed.attachments.size)

        val oversized = BotChatComposerReducer.addAttachment(
            BotChatComposerReducer.addAttachment(
                BotChatComposerState(),
                sampleAttachment("big1", 7L * 1024L * 1024L),
            ),
            sampleAttachment("big2", 6L * 1024L * 1024L),
        )
        assertEquals(1, oversized.attachments.size)
        assertNotNull(oversized.errorMessage)

        val afterSent = BotChatComposerReducer.sent(state)
        assertEquals("", afterSent.input)
        assertTrue(afterSent.attachments.isEmpty())
        assertEquals(model, afterSent.selectedModel)
    }
}
