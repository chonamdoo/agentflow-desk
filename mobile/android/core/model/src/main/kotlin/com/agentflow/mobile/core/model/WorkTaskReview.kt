package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

enum class WorkDocumentFormat(val wire: String) {
    MARKDOWN("markdown"),
    HTML("html"),
    SVG("svg"),
}

@Immutable
data class WorkDocument(val format: WorkDocumentFormat, val content: String)

@Immutable
data class WorkChoice(val id: String, val title: String, val document: WorkDocument)

@Immutable
sealed interface WorkTaskReview {
    data class Choice(val summary: String?, val choices: ImmutableList<WorkChoice>) : WorkTaskReview

    data class Approval(val summary: String?, val document: WorkDocument) : WorkTaskReview

    data class Send(
        val account: String,
        val recipients: ImmutableList<String>,
        val subject: String?,
        val body: String,
        val threadId: String?,
    ) : WorkTaskReview
}

@Immutable
data class WorkTaskOutcome(val title: String, val review: WorkTaskReview?, val chosenId: String?)

@Immutable
data class WorkTaskDetail(
    val taskId: String,
    val requestId: String? = null,
    val review: WorkTaskReview? = null,
    val context: String? = null,
    val outcome: WorkTaskOutcome? = null,
    val received: String? = null,
)

sealed interface WorkTaskAnswer {
    data class Choose(val choiceId: String) : WorkTaskAnswer

    data class Revise(val text: String) : WorkTaskAnswer

    data object Approve : WorkTaskAnswer

    data class Deny(val message: String?) : WorkTaskAnswer
}

@Immutable
data class WorkPlanItem(
    val ref: String,
    val title: String,
    val goal: String,
    val completion: String?,
    val after: ImmutableList<String> = persistentListOf(),
    val check: String? = null,
    val files: ImmutableList<String> = persistentListOf(),
) {
    val finish: String?
        get() = when (completion) {
            "checks" -> "검사를 모두 통과하면 완료"
            "human_choice" -> "결과 하나를 고르면 완료"
            "human_approval" -> "결과를 승인하면 완료"
            else -> null
        }
}

@Immutable
data class WorkPlan(val batchId: String, val items: ImmutableList<WorkPlanItem>)
