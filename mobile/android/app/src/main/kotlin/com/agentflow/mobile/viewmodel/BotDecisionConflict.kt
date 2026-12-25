package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.domain.repository.ParityFailureException

internal object BotDecisionConflict {
    const val SHOWN_AGAIN = "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 보고 다시 눌러 주세요."
    const val NOT_READ_AGAIN =
        "그 사이 다른 곳에서 목록이 바뀌어 저장하지 않았어요. 새 목록을 불러오지 못했으니 새로 고친 뒤 다시 눌러 주세요."

    fun matches(error: Throwable): Boolean =
        (error as? ParityFailureException)?.code == "dashboard_decisions_conflict"

    fun leftUnread(error: Throwable): Boolean {
        val failure = error as? ParityFailureException ?: return false
        return failure.code == "network_error" || failure.httpStatus in 500..599
    }
}
