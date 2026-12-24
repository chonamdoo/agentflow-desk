package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

enum class ReportedTodoStatus(val labelKo: String) {
    PENDING("대기"),
    IN_PROGRESS("진행 중"),
    COMPLETED("완료"),
    CANCELLED("취소"),
    UNKNOWN("미확인"),
    ;

    companion object {
        fun fromWire(raw: String?): ReportedTodoStatus = when (raw?.trim()?.lowercase()) {
            "pending", "open", "todo" -> PENDING
            "in_progress", "running", "active" -> IN_PROGRESS
            "completed", "done" -> COMPLETED
            "cancelled", "canceled", "dropped" -> CANCELLED
            else -> UNKNOWN
        }
    }
}

@Immutable
data class ReportedTodoEntry(
    val text: String,
    val status: ReportedTodoStatus,
)

@Immutable
data class ReportedTodoList(
    val itemId: String,
    val todos: ImmutableList<ReportedTodoEntry>,
) {
    val completedCount: Int
        get() = todos.count { it.status == ReportedTodoStatus.COMPLETED }

    val activeCount: Int
        get() = todos.count { it.status != ReportedTodoStatus.CANCELLED }
}

object ReportedTodoJsonParser {
    fun parse(item: JsonObject): ReportedTodoList? {
        if (item.string("kind")?.trim()?.lowercase() != "todo_list") return null
        val todos = (item["todos"] as? JsonArray).orEmpty().mapNotNull { element ->
            val todo = element as? JsonObject ?: return@mapNotNull null
            val text = (todo.string("text") ?: todo.string("content"))?.trim().orEmpty()
            if (text.isEmpty()) null else ReportedTodoEntry(text, ReportedTodoStatus.fromWire(todo.string("status")))
        }
        return ReportedTodoList(itemId = item.string("id").orEmpty(), todos = todos.toImmutableList())
    }

    private fun JsonObject.string(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content
}
