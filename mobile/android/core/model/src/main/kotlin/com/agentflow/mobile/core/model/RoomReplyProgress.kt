package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.serialization.Serializable

@Immutable
@Serializable
data class RoomReplyPair(
    val originMessageId: String,
    val recipientId: String,
    val executed: Boolean,
    val handedOff: Boolean,
    val replyMessageId: String?,
    val outcome: String? = null,
    val retryAfter: String? = null,
    val resolvedAt: Long? = null,
) {
    fun label(name: String): String = buildList {
        add(name)
        if (executed) add("실행 확인")
        if (handedOff) add("인계 확인")
        add(if (replyMessageId != null) "답장 확인" else "답장 미확인")
    }.joinToString(" · ")
}

@Immutable
@Serializable
data class RoomReplyProgress(
    val chainId: String,
    val complete: Boolean,
    val pairs: List<RoomReplyPair>,
    val settled: Boolean? = null,
    val result: String? = null,
    val answeredCount: Int? = null,
    val skippedCount: Int? = null,
) {
    val label: String
        get() = (if (complete) "답장 완료 " else "답장 ") +
            "${pairs.count { it.replyMessageId != null }}/${pairs.size}"

    fun matches(active: String?): Boolean {
        fun valid(id: String) = id.length in 1..200 && id == id.trim() && id != "." && id != ".."
        if (!valid(chainId) || (active != null && active != chainId) || pairs.isEmpty()) return false
        val seen = mutableSetOf<Pair<String, String>>()
        val replies = mutableSetOf<String>()
        return pairs.all { pair ->
            val reply = pair.replyMessageId
            valid(pair.originMessageId) && valid(pair.recipientId) &&
                seen.add(pair.originMessageId to pair.recipientId) &&
                if (reply == null) !complete else {
                    valid(reply) && reply != pair.originMessageId && pair.executed && replies.add(reply)
                }
        }
    }
}
