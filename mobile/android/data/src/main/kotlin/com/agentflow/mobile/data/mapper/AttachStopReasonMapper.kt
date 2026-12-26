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
        "no_scope" -> "실행 범위가 없어 작업을 이어 붙일 수 없어요. 범위를 다시 잡은 뒤 새로 시작해 주세요."
        "unsupported" -> "자동으로 이어 붙이기 힘든 도구예요."
        "needs_interactive_session" -> "자동 실행 권한 설정이 없어 직접 대화를 열어야 해요."
        "provider_not_locked" -> "허용 목록에 없는 도구라 작업을 붙일 수 없어요."
        "backed_off" -> listOfNotNull(
            "자주 멈춰서 잠시 쉬는 중이에요",
            entry.count?.let { "${it}회" },
            clock(entry.until, zone)?.let { "다시 해 볼 시각: $it" },
        ).joinToString(" · ")
        "stalled" -> listOfNotNull(
            "진전이 없어 잠시 멈췄어요",
            entry.count?.let { "${it}턴" },
        ).joinToString(" · ")
        else -> "붙이지 못함"
    }

    private fun nextStep(code: String?): String = when (code) {
        "no_scope" -> "컴퓨터에서 실행 범위를 다시 잡은 뒤 새로 시작해 주세요."
        "unsupported" -> "컴퓨터에서 직접 이어 하거나, 다른 도구로 새로 시작해 주세요."
        "needs_interactive_session" -> "컴퓨터에서 직접 대화를 열거나, 프로젝트 권한 설정을 확인해 주세요."
        "provider_not_locked" -> "컴퓨터에서 이 도구가 설치되고 허용됐는지 확인해 주세요."
        "backed_off" -> "조금 기다리면 자동으로 다시 시도해요. 계속되면 컴퓨터에서 확인해 주세요."
        "stalled" -> "컴퓨터에서 작업 상태를 본 뒤 '다시 붙이기'를 눌러 주세요."
        else -> "컴퓨터에서 이 작업의 상태를 확인해 주세요."
    }

    private fun clock(until: String?, zone: ZoneId): String? =
        DeskMappers.parseInstantMs(until)?.let {
            DateTimeFormatter.ofPattern("HH:mm", Locale.KOREA).format(Instant.ofEpochMilli(it).atZone(zone))
        }
}
