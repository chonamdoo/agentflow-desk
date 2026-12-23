package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.intOrNull

@Immutable
data class SessionWorkRow(
    val rowId: String,
    val title: String,
    val status: String = "",
    val summary: String = "",
    val detail: String = "",
    val isFailed: Boolean = false,
    val isNote: Boolean = false,
)

object SessionWorkJsonParser {
    private val SHOWN_ELSEWHERE = setOf(
        "user_message",
        "assistant_message",
        "agent_message",
        "error",
        "user_question",
        "todo_list",
        "subagent",
        "followups",
        "completion_check",
    )

    fun parseItem(item: JsonObject, fallbackId: String): SessionWorkRow? {
        val kind = item.text("kind")?.trim().orEmpty()
        if (kind.isEmpty() || kind.lowercase() in SHOWN_ELSEWHERE) return null
        val rowId = item.text("id")?.takeIf { it.isNotBlank() } ?: fallbackId
        val rawStatus = item.text("status")?.trim().orEmpty()
        val exitCode = (item["exitCode"] as? JsonPrimitive)?.intOrNull?.takeIf { it != 0 }
        val errorMessage = (item["error"] as? JsonObject)?.text("message")?.trim().orEmpty()
        val failed = exitCode != null || errorMessage.isNotEmpty() || rawStatus == "failed" || rawStatus == "declined"
        val isTool = kind.lowercase() == "tool_call"
        val (title, summary) = if (isTool) toolHeadline(item) else kind to otherSummary(item)
        val output = item["output"] as? JsonObject
        val detail = listOf(
            summary,
            if (isTool) changedFiles(item) else item.text("text").orEmpty(),
            output?.text("text").orEmpty(),
            if (output?.flag("truncated") == true) "… 출력 일부만 표시" else "",
            errorMessage,
            exitCode?.let { "종료 코드 $it" }.orEmpty(),
        ).filter { it.isNotBlank() }.distinct().joinToString("\n\n")
        return SessionWorkRow(
            rowId = rowId,
            title = title,
            status = statusLabel(if (failed && (rawStatus == "completed" || rawStatus.isEmpty())) "failed" else rawStatus),
            summary = summary,
            detail = detail,
            isFailed = failed,
        )
    }

    fun parseFileEvidence(item: JsonObject, itemId: String): List<SessionWorkRow> {
        val evidence = item["fileEvidence"] as? JsonObject ?: return emptyList()
        val rows = mutableListOf<SessionWorkRow>()
        val proposed = mutableMapOf<List<String>, Int>()
        (evidence["files"] as? JsonArray).orEmpty().forEachIndexed { index, element ->
            val file = element as? JsonObject ?: return@forEachIndexed
            val path = file.text("path")?.takeIf { it.isNotBlank() } ?: return@forEachIndexed
            val action = file.text("action").orEmpty()
            val state = file.text("state").orEmpty()
            val patch = file.text("patch").orEmpty()
            val cut = if (file.flag("patchTruncated")) "… 변경 내용 일부만 표시" else ""
            val key = listOf(path, action, patch, cut)
            val earlier = proposed.remove(key)
            val row = SessionWorkRow(
                rowId = earlier?.let { rows[it].rowId } ?: "$itemId:file:$index",
                title = actionLabel(action),
                status = fileStateLabel(state),
                summary = path,
                detail = listOf(path, patch, cut).filter { it.isNotBlank() }.joinToString("\n\n"),
                isFailed = state == "failed",
            )
            if (earlier == null) rows += row else rows[earlier] = row
            if (state == "proposed" && patch.isNotBlank()) proposed[key] = earlier ?: rows.lastIndex
        }
        if (!evidence.flag("truncated")) return rows
        return rows + SessionWorkRow(rowId = "$itemId:file:more", title = "파일 기록 일부만 표시", isNote = true)
    }

    private fun toolHeadline(item: JsonObject): Pair<String, String> {
        val input = item["input"] as? JsonObject
        val toolKind = item.text("toolKind").orEmpty()
        val toolName = item.text("toolName")?.takeIf { it.isNotBlank() }
        val given = item.text("title")?.takeIf { it.isNotBlank() }
        fun field(vararg keys: String): String =
            keys.firstNotNullOfOrNull { key -> (item.text(key) ?: input?.text(key))?.takeIf { it.isNotBlank() } }.orEmpty()
        return when (toolKind) {
            "command" -> "명령 실행" to field("command").ifEmpty { given.orEmpty() }
            "file_edit" -> "파일 수정" to changedPaths(item).ifEmpty { given ?: toolName.orEmpty() }
            "file_read" -> "파일 읽기" to field("path", "file_path").ifEmpty { given.orEmpty() }
            "search" -> "검색" to field("query", "pattern").ifEmpty { given.orEmpty() }
            "web" -> "웹" to (given ?: field("url", "query"))
            "browser" -> "브라우저" to (given ?: listOf(field("action"), field("url")).filter { it.isNotEmpty() }.joinToString(" "))
            "mcp" -> (
                given
                    ?: listOf(field("server"), field("tool")).filter { it.isNotEmpty() }.joinToString(" · ")
                        .ifEmpty { toolName ?: toolKind }
                ) to ""
            else -> (toolName ?: toolKind.ifEmpty { "tool_call" }) to given.orEmpty()
        }
    }

    private fun otherSummary(item: JsonObject): String =
        listOf("title", "message", "summary", "label")
            .firstNotNullOfOrNull { key -> item.text(key)?.takeIf { it.isNotBlank() } }
            .orEmpty()

    private fun changes(item: JsonObject): List<JsonObject> =
        (item["changes"] as? JsonArray).orEmpty().filterIsInstance<JsonObject>()

    private fun changedPaths(item: JsonObject): String {
        val paths = changes(item).mapNotNull { it.text("path")?.takeIf(String::isNotBlank) }
        return if (paths.size > 1) "파일 ${paths.size}개" else paths.firstOrNull().orEmpty()
    }

    private fun changedFiles(item: JsonObject): String =
        changes(item).joinToString("\n\n") { change ->
            listOf(change.text("path").orEmpty(), change.text("diff").orEmpty())
                .filter { it.isNotBlank() }
                .joinToString("\n")
        }

    private fun statusLabel(raw: String): String = when (raw) {
        "in_progress" -> "실행 중"
        "completed" -> "완료"
        "failed" -> "실패"
        "declined" -> "거절됨"
        "cancelled" -> "취소됨"
        else -> raw
    }

    private fun actionLabel(raw: String): String = when (raw) {
        "read" -> "파일 읽기"
        "edit" -> "파일 수정"
        "add" -> "파일 추가"
        "delete" -> "파일 삭제"
        "rename" -> "파일 이름 변경"
        else -> raw.ifBlank { "파일" }
    }

    private fun fileStateLabel(raw: String): String = when (raw) {
        "requested" -> "요청됨"
        "proposed" -> "제안됨"
        "applied" -> "적용됨"
        "reported" -> "보고됨"
        "read" -> "읽음"
        "failed" -> "실패"
        else -> raw
    }

    private fun JsonObject.text(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

    private fun JsonObject.flag(key: String): Boolean =
        (this[key] as? JsonPrimitive)?.booleanOrNull == true
}
