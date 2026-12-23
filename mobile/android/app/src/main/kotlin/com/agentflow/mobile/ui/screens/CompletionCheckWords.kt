package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.AutomaticReturn
import com.agentflow.mobile.core.model.CompletionCheck
import com.agentflow.mobile.core.model.CompletionCheckFailure
import com.agentflow.mobile.core.model.CompletionCheckUsageFailure
import com.agentflow.mobile.ui.UiFormat
import java.util.Locale

internal enum class CompletionCheckTone { RUNNING, PASSED, FAILED, NEUTRAL }

internal data class CompletionCheckRow(val title: String, val note: String?, val value: String)

internal data class CompletionCheckPresentation(
    val title: String,
    val detail: String? = null,
    val badge: String = NOT_RUN_BADGE,
    val tone: CompletionCheckTone = CompletionCheckTone.NEUTRAL,
    val failures: List<CompletionCheckRow> = emptyList(),
    val cost: List<CompletionCheckRow> = emptyList(),
)

internal fun automaticReturnText(sent: AutomaticReturn): String =
    "검사 결과를 봇에게 저절로 돌려줬어요" + sent.number?.let { " · ${it}번째" }.orEmpty()

internal fun completionCheckPresentation(check: CompletionCheck): CompletionCheckPresentation = when {
    hasUnknownReason(check) -> CompletionCheckPresentation(NOT_RUN_TITLE)
    else -> knownPresentation(check)
}

internal fun completionCheckUsageFailureText(error: Throwable): String =
    (error as? CompletionCheckUsageFailure)?.reason ?: "사용량을 불러오지 못했어요."

private const val NOT_RUN_TITLE = "실행하지 못함"
private const val NOT_RUN_BADGE = "안 함"
private const val UNKNOWN = "모름"
private const val LOADING = "불러오는 중…"

private fun knownPresentation(check: CompletionCheck): CompletionCheckPresentation = when (check.state) {
    "check_pending" -> running(
        check,
        title = if (check.stopDetail == "check_group_unverified") {
            "앞선 검사가 끝나기를 기다리고 있어요"
        } else {
            "검사를 기다리고 있어요"
        },
        detail = null,
        badge = "대기",
    )
    "check_running" -> running(
        check,
        title = "검사하는 중이에요",
        detail = if ((check.returnedCount ?: 0) >= 1) {
            "봇이 고친 뒤 정해 둔 명령을 다시 실행해요."
        } else {
            "답변이 끝나서 정해 둔 명령을 실행해요."
        },
    )
    "retry_queued" -> running(check, "실패한 검사를 봇에게 돌려주고 있어요", fixingText(check))
    "retry_running" -> running(check, "실패한 검사를 고치고 있어요", fixingText(check))
    "reported" -> reported(check)
    else -> CompletionCheckPresentation(NOT_RUN_TITLE)
}

private fun running(check: CompletionCheck, title: String, detail: String?, badge: String = "진행 중") =
    CompletionCheckPresentation(
        title = title,
        detail = detail,
        badge = badge,
        tone = CompletionCheckTone.RUNNING,
        failures = failureRows(check, "지난번 결과"),
        cost = if (check.state.orEmpty().startsWith("retry_") || (check.returnedCount ?: 0) >= 1) {
            costRows(check, withLimit = true)
        } else {
            emptyList()
        },
    )

private fun fixingText(check: CompletionCheck): String =
    if (check.failures.isEmpty()) "고친 뒤 다시 검사해요." else "지난번에 ${check.failures.size}개가 실패했어요. 고친 뒤 다시 검사해요."

private fun reported(check: CompletionCheck): CompletionCheckPresentation = when (check.status) {
    "passed" -> CompletionCheckPresentation(
        title = "검사 통과",
        detail = timesText(check)?.let { "$it 고친 뒤 통과했어요." },
        badge = "통과",
        tone = CompletionCheckTone.PASSED,
        cost = costRows(check, withLimit = false),
    )
    "failed" -> CompletionCheckPresentation(
        title = "검사 실패",
        detail = reasonText(check),
        badge = "실패",
        tone = if (check.stopDetail == "unattended_write_unavailable") {
            CompletionCheckTone.NEUTRAL
        } else {
            CompletionCheckTone.FAILED
        },
        failures = failureRows(check, "마지막 결과"),
        cost = costRows(check, withLimit = false),
    )
    "not_run" -> CompletionCheckPresentation(
        title = NOT_RUN_TITLE,
        detail = reasonText(check),
        cost = if ((check.returnedCount ?: 0) >= 1) costRows(check, withLimit = false) else emptyList(),
    )
    else -> CompletionCheckPresentation(NOT_RUN_TITLE)
}

private fun failureRows(check: CompletionCheck, whenText: String): List<CompletionCheckRow> = check.failures.map {
    CompletionCheckRow(it.command, listOfNotNull(whenText, exitText(it)).joinToString(" · "), "실패")
}

private fun exitText(failure: CompletionCheckFailure): String? = when {
    failure.timedOut -> "시간이 넘었어요"
    else -> failure.exitCode?.let { "종료 코드 $it" }
}

private fun costRows(check: CompletionCheck, withLimit: Boolean): List<CompletionCheckRow> {
    val returned = check.returnedCount
    val limit = check.maxReturns?.takeIf { withLimit }
    return listOf(
        CompletionCheckRow(
            "저절로 이어 한 횟수",
            null,
            if (returned == null) UNKNOWN else "${returned}번" + limit?.let { " / 최대 ${it}번" }.orEmpty(),
        ),
        usageRow(check),
    )
}

private fun usageRow(check: CompletionCheck): CompletionCheckRow {
    val title = "그동안 쓴 양"
    if (check.returnedCount == 0) return CompletionCheckRow(title, null, "없음")
    if (check.isUsageLoading) return CompletionCheckRow(title, null, LOADING)
    check.usageFailure?.let { return CompletionCheckRow(title, it, UNKNOWN) }
    val usage = check.usage ?: return CompletionCheckRow(title, "이 대화의 합계만 알 수 있어요.", UNKNOWN)
    val tokens = usage.totalTokens ?: return CompletionCheckRow(title, "아직 받지 못한 기록이 있어요.", UNKNOWN)
    val note = usage.unknownTurns.takeIf { it > 0 }?.let { "${it}개 턴은 모름" }
    val amount = listOfNotNull(String.format(Locale.US, "토큰 %,d", tokens), usage.costUsd?.let(::costText))
    return CompletionCheckRow(title, note, amount.joinToString(" · "))
}

private fun costText(costUsd: Double): String = when {
    costUsd > 0.0 && costUsd < 0.01 -> "$0.01 미만"
    else -> "약 ${UiFormat.usd(costUsd)}"
}

private fun timesText(check: CompletionCheck): String? = when (val returned = check.returnedCount ?: 0) {
    0 -> null
    1 -> "한 번"
    2 -> "두 번"
    3 -> "세 번"
    else -> "${returned}번"
}

private val REASON_TEXTS = mapOf(
    "no_progress" to "바뀐 것이 없어 멈췄어요. 어떻게 할지 말해 주세요.",
    "retry_unavailable" to "자동으로 고치지 않았어요. 이어서 말하면 고칠 수 있어요.",
    "interrupted" to "중간에 끊겼어요.",
    "approval_required" to "검사 명령이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 새 명령을 보고 다시 승인해 주세요.",
    "remote_host" to "원격 프로젝트에서는 아직 검사하지 않아요.",
    "check_error" to "검사를 시작하지 못했어요.",
)

private val STOPPED_TEXTS = mapOf(
    "user_message" to "새 메시지를 보내서 멈췄어요.",
    "cancel" to "취소해서 멈췄어요.",
    "estop" to "비상 정지로 멈췄어요.",
    "project_paused" to "프로젝트를 멈춰서 검사도 멈췄어요.",
    "provider_disabled" to "프로바이더를 꺼서 멈췄어요.",
    "usage_limit" to "사용량 한도에 닿아 멈췄어요.",
    "policy_denied" to "권한 규칙 때문에 멈췄어요.",
    "approval_changed" to "검사 명령이나 승인이 바뀌어서 멈췄어요. 웹의 프로젝트 설정에서 명령을 보고 다시 승인해 주세요.",
    "feature_disabled" to "기능이 꺼져서 멈췄어요.",
)

private fun hasUnknownReason(check: CompletionCheck): Boolean {
    val reason = check.reason
    val stoppedBy = check.stoppedBy
    return (reason != null && reason != "stopped" && reason != "limit_reached" && reason !in REASON_TEXTS) ||
        (stoppedBy != null && stoppedBy !in STOPPED_TEXTS)
}

private fun reasonText(check: CompletionCheck): String? = when (val reason = check.reason) {
    null -> null
    "stopped" -> check.stoppedBy?.let { STOPPED_TEXTS[it] }
    "limit_reached" -> listOfNotNull(timesText(check), "고쳤지만 통과하지 못해서 멈췄어요. 어떻게 할지 말해 주세요.").joinToString(" ")
    else -> REASON_TEXTS[reason]
}
