package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.domain.mvi.RoomThreadReducer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RoomReplyProgressTest {
    private fun payload(all: Boolean, complete: Boolean, duplicate: Boolean = false) = Json.parseToJsonElement(
        """{"replyProgress":{"chainId":"c","complete":$complete,"pairs":[
            {"originMessageId":"q2","recipientId":"a","executed":true,"handedOff":false,"replyMessageId":"r2"},
            {"originMessageId":"q1","recipientId":"a","executed":true,"handedOff":false,"replyMessageId":"r1"},
            {"originMessageId":"q1","recipientId":"b","executed":true,"handedOff":true,"replyMessageId":${if (all) kotlinx.serialization.json.JsonPrimitive("r3") else "null"}},
            {"originMessageId":"q2","recipientId":"b","executed":true,"handedOff":false,"replyMessageId":${if (duplicate) kotlinx.serialization.json.JsonPrimitive("r2") else if (all) kotlinx.serialization.json.JsonPrimitive("r4") else "null"}}
        ]}}""",
    ).jsonObject

    @Test fun onlyDistinctConfirmedPairsCount() {
        val progress = requireNotNull(payload(false, false).progressFor("c"))
        assertEquals("답장 2/4", progress.label)
        assertEquals("q2", progress.pairs.single { it.replyMessageId == "r2" }.originMessageId)
        assertEquals("B · 실행 확인 · 인계 확인 · 답장 미확인", progress.pairs[2].label("B"))
        assertEquals("답장 4/4", payload(true, false).progressFor("c")?.label)
        assertEquals("답장 완료 4/4", payload(true, true).progressFor("c")?.label)
        assertNull(payload(false, true).progressFor("c"))
        assertNull(payload(true, true, true).progressFor("c"))
        assertNull(payload(true, true).progressFor("another"))
        assertNull(Json.parseToJsonElement("{}").jsonObject.progressFor("c"))
    }

    @Test fun unknownEvidenceFieldsAreNotAccepted() {
        val valid = payload(false, false).toString()
        for (field in listOf("chainId", "originMessageId")) {
            val extra = valid.replaceFirst("\"$field\":", "\"unexpected\":true,\"$field\":")
            assertNull(Json.parseToJsonElement(extra).jsonObject.progressFor("c"))
        }
    }

    @Test fun degradationFieldsDecodeAndRejectUnknownKeys() {
        val raw = """{"replyProgress":{
            "chainId":"c",
            "complete":false,
            "settled":true,
            "result":"partial",
            "answeredCount":1,
            "skippedCount":1,
            "pairs":[
                {"originMessageId":"q1","recipientId":"a","outcome":"answered","executed":true,"handedOff":false,"replyMessageId":"r1","resolvedAt":1700000000000},
                {"originMessageId":"q1","recipientId":"b","outcome":"skipped_quota","retryAfter":"2026-12-30T00:00:00Z","resolvedAt":1700000000100,"executed":false,"handedOff":false,"replyMessageId":null}
            ]
        }}"""
        val progress = requireNotNull(Json.parseToJsonElement(raw).jsonObject.progressFor("c"))
        assertEquals(true, progress.settled)
        assertEquals("partial", progress.result)
        assertEquals(1, progress.answeredCount)
        assertEquals(1, progress.skippedCount)
        assertEquals("answered", progress.pairs[0].outcome)
        assertEquals(1700000000000L, progress.pairs[0].resolvedAt)
        assertEquals("skipped_quota", progress.pairs[1].outcome)
        assertEquals("2026-12-30T00:00:00Z", progress.pairs[1].retryAfter)
        assertEquals(1700000000100L, progress.pairs[1].resolvedAt)
        for (field in listOf("settled", "outcome")) {
            val extra = raw.replaceFirst("\"$field\":", "\"unexpected\":true,\"$field\":")
            assertNull(Json.parseToJsonElement(extra).jsonObject.progressFor("c"))
        }
    }

    @Test fun legacyCompletionCannotReplaceAnotherChain() {
        val frame = """{"type":"room.chain_completed","payload":{"roomId":"r","chainId":"old","turnSeq":1}}"""
        val event = DeskRealtimeEventParser.parseFrame(frame).single()
        val room = RoomSummary(
            "r", "room", "normal", 2, 1, 8, "active",
            activeChainId = "c", replyProgress = payload(false, false).progressFor("c"),
        )
        val loaded = RoomThreadReducer.loaded(RoomThreadReducer.opening("r"), room)
        assertEquals(loaded, RoomThreadReducer.applyRealtime(loaded, event))
        val current = DeskRealtimeEventParser.parseFrame(frame.replace("old", "c")).single()
        assertNull(RoomThreadReducer.applyRealtime(loaded, current).room?.replyProgress)
    }

    @Test fun reconnectAndMissingDetailRemoveOldCompletion() {
        val room = RoomSummary("r", "room", "normal", 2, 1, 8, "completed", replyProgress = payload(true, true).progressFor("c"))
        val loaded = RoomThreadReducer.loaded(RoomThreadReducer.opening("r"), room)
        assertEquals("답장 완료 4/4", loaded.room?.replyProgress?.label)
        assertNull(RoomThreadReducer.loaded(loaded, room.copy(replyProgress = null)).room?.replyProgress)
        assertNull(RoomThreadReducer.loadFailed(loaded, "권한 없음").room?.replyProgress)
        assertNull(RoomThreadReducer.applyRealtime(loaded, DeskRealtimeEvent.Reconnected("ws", 0L)).room?.replyProgress)
        assertNull(RoomThreadReducer.applyRealtime(loaded, DeskRealtimeEvent.RoomCompleted("r", "c", timestampEpochMs = 1L)).room?.replyProgress)
    }
}
