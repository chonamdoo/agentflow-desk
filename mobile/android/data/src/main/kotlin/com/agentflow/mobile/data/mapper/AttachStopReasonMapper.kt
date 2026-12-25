package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.AttachStopReason
import com.agentflow.mobile.core.network.dto.AfAttachBlockedDto
import com.agentflow.mobile.core.network.dto.AfStateDto
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale

object AttachStopReasonMapper {
    fun find(
        af: AfStateDto?,
        projectId: String,
        runId: String,
        zone: ZoneId = ZoneId.systemDefault(),
    ): AttachStopReason? =
        af?.attach?.blocked.orEmpty()
            .firstOrNull { it.project == projectId && it.run == runId }
            ?.let { AttachStopReason(summary = summary(it, zone), nextStep = nextStep(it.code)) }

    private fun summary(entry: AfAttachBlockedDto, zone: ZoneId): String = when (entry.code) {
        "no_scope" -> "격리 설정 없이 시작한 작업이라 AI가 이어서 하지 못해요."
        "unsupported" -> "이 프로바이더는 작업을 자동으로 이어서 하지 못해요."
        "needs_interactive_session" -> "지금 권한으로는 AI가 혼자 이어서 하지 못해요."
        "provider_not_locked" -> "이 프로바이더의 실행 파일을 확인하지 못해 시작하지 못했어요."
        "backed_off" -> listOfNotNull(
            "시작하자마자 꺼지는 일이 되풀이돼 잠시 쉬고 있어요",
            entry.count?.let { "${it}회" },
            clock(entry.until, zone)?.let { "${it}에 다시 시도" },
        ).joinToString(" · ")
        "stalled" -> listOfNotNull(
            "진행이 없어서 멈췄어요",
            entry.count?.let { "${it}턴" },
        ).joinToString(" · ")
        else -> "붙이지 못함"
    }

    private fun nextStep(code: String?): String = when (code) {
        "no_scope" -> "컴퓨터에서 af scope init을 실행한 뒤 작업을 새로 시작해 주세요."
        "unsupported" -> "컴퓨터에서 직접 이어서 하거나 다른 프로바이더로 새로 시작해 주세요."
        "needs_interactive_session" -> "컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요."
        "provider_not_locked" -> "컴퓨터에서 프로바이더가 설치돼 있는지 확인해 주세요."
        "backed_off" -> "기다리면 자동으로 다시 시도해요. 계속되면 컴퓨터에서 이 작업을 확인해 주세요."
        "stalled" -> "컴퓨터에서 작업을 확인한 뒤 '다시 붙이기'를 눌러 주세요."
        else -> "컴퓨터에서 이 작업의 상태를 확인해 주세요."
    }

    private fun clock(until: String?, zone: ZoneId): String? =
        DeskMappers.parseInstantMs(until)?.let {
            DateTimeFormatter.ofPattern("HH:mm", Locale.KOREA).format(Instant.ofEpochMilli(it).atZone(zone))
        }
}
