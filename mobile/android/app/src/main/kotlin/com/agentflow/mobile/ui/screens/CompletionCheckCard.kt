package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckFailure
import com.agentflow.mobile.core.model.ProjectSessionMessage

internal enum class CompletionCheckTone { RUNNING, PASSED, FAILED, NEUTRAL }

internal data class CompletionCheckPresentation(
    val title: String,
    val lines: List<String> = emptyList(),
    val tone: CompletionCheckTone = CompletionCheckTone.NEUTRAL,
)

@Immutable
internal data class SessionTranscriptRow(
    val key: String,
    val messageIndex: Int? = null,
    val check: CompletionCheck? = null,
)

internal fun sessionTranscriptRows(
    messages: List<ProjectSessionMessage>,
    checks: List<CompletionCheck>,
): List<SessionTranscriptRow> {
    val messageIds = messages.mapTo(mutableSetOf()) { it.messageId }
    fun rows(items: List<CompletionCheck>) = items.map { SessionTranscriptRow("completion-check-${it.id}", check = it) }
    val (first, anchored) = checks.partition { it.afterMessageId == null }
    val (placed, last) = anchored.partition { it.afterMessageId in messageIds }
    val byMessage = placed.groupBy { it.afterMessageId }
    return buildList {
        addAll(rows(first))
        messages.forEachIndexed { index, message ->
            add(SessionTranscriptRow(message.messageId, messageIndex = index))
            addAll(rows(byMessage[message.messageId].orEmpty()))
        }
        addAll(rows(last))
    }
}

internal fun completionCheckPresentation(check: CompletionCheck): CompletionCheckPresentation = when {
    hasUnknownReason(check) -> CompletionCheckPresentation(NOT_RUN_TITLE)
    else -> knownPresentation(check)
}

private fun knownPresentation(check: CompletionCheck): CompletionCheckPresentation = when (check.state) {
    "check_pending" -> running(
        check,
        if (check.stopDetail == "check_group_unverified") "앞선 검사가 아직 끝나지 않아 기다리는 중" else "검사를 기다리는 중",
    )
    "check_running" -> running(check, "검사하는 중")
    "retry_queued" -> running(check, "실패를 돌려보내는 중" + progress(check))
    "retry_running" -> running(check, "고치는 중" + progress(check))
    "reported" -> reported(check)
    else -> CompletionCheckPresentation(NOT_RUN_TITLE)
}

private const val NOT_RUN_TITLE = "실행하지 못함"

private fun running(check: CompletionCheck, title: String) = CompletionCheckPresentation(
    title = title,
    lines = check.failures.map { "지난번 실패한 명령: ${failureText(it)}" },
    tone = CompletionCheckTone.RUNNING,
)

private fun reported(check: CompletionCheck): CompletionCheckPresentation {
    val returned = check.returnedCount ?: 0
    return when (check.status) {
        "passed" -> CompletionCheckPresentation(
            title = "검사 통과",
            lines = listOfNotNull("${returned}번 고친 뒤 통과".takeIf { returned >= 1 }),
            tone = CompletionCheckTone.PASSED,
        )
        "failed" -> CompletionCheckPresentation(
            title = "검사 실패",
            lines = listOfNotNull(reasonText(check), autoTurnText(check)) +
                check.failures.map { "실패한 명령: ${failureText(it)}" },
            tone = if (check.stopDetail == "unattended_write_unavailable") {
                CompletionCheckTone.NEUTRAL
            } else {
                CompletionCheckTone.FAILED
            },
        )
        "not_run" -> CompletionCheckPresentation(
            title = NOT_RUN_TITLE,
            lines = listOfNotNull(reasonText(check), autoTurnText(check)),
        )
        else -> CompletionCheckPresentation(NOT_RUN_TITLE)
    }
}

private fun progress(check: CompletionCheck): String {
    val returned = check.returnedCount ?: return ""
    val max = check.maxReturns ?: return ""
    return " ($returned/$max)"
}

private fun autoTurnText(check: CompletionCheck): String? {
    val returned = check.returnedCount ?: 0
    return "자동 턴 ${returned}번".takeIf { returned >= 1 && check.reason != "limit_reached" }
}

private fun failureText(failure: CompletionCheckFailure): String = when {
    failure.timedOut -> "${failure.command} (시간 초과)"
    failure.exitCode != null -> "${failure.command} (종료 코드 ${failure.exitCode})"
    else -> failure.command
}

private val REASON_TEXTS = mapOf(
    "limit_reached" to "3번 고쳤지만 통과하지 못했어요",
    "no_progress" to "바뀐 것이 없어 멈췄어요",
    "retry_unavailable" to "자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요",
    "interrupted" to "중간에 끊겼어요",
    "approval_required" to "검사 명령을 다시 승인해야 해요",
    "remote_host" to "원격 프로젝트에서는 아직 검사하지 않아요",
    "check_error" to "검사를 시작하지 못했어요",
)

private val STOPPED_TEXTS = mapOf(
    "user_message" to "새 메시지를 보내서 멈췄어요",
    "cancel" to "취소해서 멈췄어요",
    "estop" to "비상 정지로 멈췄어요",
    "project_paused" to "프로젝트를 멈춰서 검사도 멈췄어요",
    "provider_disabled" to "프로바이더를 꺼서 멈췄어요",
    "usage_limit" to "사용량 한도에 닿아 멈췄어요",
    "policy_denied" to "권한 규칙 때문에 멈췄어요",
    "approval_changed" to "검사 명령이나 승인이 바뀌어 멈췄어요",
    "feature_disabled" to "기능이 꺼져서 멈췄어요",
)

private fun hasUnknownReason(check: CompletionCheck): Boolean {
    val reason = check.reason
    val stoppedBy = check.stoppedBy
    return (reason != null && reason != "stopped" && reason !in REASON_TEXTS) ||
        (stoppedBy != null && stoppedBy !in STOPPED_TEXTS)
}

private fun reasonText(check: CompletionCheck): String? {
    val key = (if (check.reason == "stopped") check.stoppedBy else check.reason) ?: return null
    return if (check.reason == "stopped") STOPPED_TEXTS[key] else REASON_TEXTS[key]
}

@Composable
internal fun CompletionCheckCard(check: CompletionCheck, modifier: Modifier = Modifier) {
    val presentation = completionCheckPresentation(check)
    NoticeBox(
        title = presentation.title,
        body = presentation.lines.joinToString("\n"),
        modifier = modifier
            .testTag("completion_check_${check.id}")
            .semantics(mergeDescendants = true) {},
        tone = if (presentation.tone == CompletionCheckTone.FAILED) NoticeTone.DANGER else NoticeTone.INFO,
        icon = when (presentation.tone) {
            CompletionCheckTone.RUNNING -> DsIcons.Hourglass
            CompletionCheckTone.PASSED -> DsIcons.CheckCircle
            CompletionCheckTone.FAILED -> DsIcons.Warning
            CompletionCheckTone.NEUTRAL -> DsIcons.Info
        },
    )
}
