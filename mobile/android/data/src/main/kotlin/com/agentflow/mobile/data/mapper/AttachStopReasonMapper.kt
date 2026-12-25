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
        "no_scope" -> "실행 범위가 없어 워커를 붙일 수 없습니다. 실행 범위를 초기화한 뒤 새로 시작해 주세요."
        "unsupported" -> "자동 연결을 지원하지 않는 프로바이더입니다."
        "needs_interactive_session" -> "비대화형 권한 방식이 없어 대화형 세션이 필요합니다."
        "provider_not_locked" -> "프로바이더 잠금 목록에 없어 워커를 붙일 수 없습니다."
        "backed_off" -> listOfNotNull(
            "빠른 종료가 반복되어 잠시 쉬는 중입니다",
            entry.count?.let { "${it}회" },
            clock(entry.until, zone)?.let { "재시도 예정: $it" },
        ).joinToString(" · ")
        "stalled" -> listOfNotNull(
            "진전 없는 턴이 이어져 연결이 멈췄습니다",
            entry.count?.let { "${it}턴" },
        ).joinToString(" · ")
        else -> "붙이지 못함"
    }

    private fun nextStep(code: String?): String = when (code) {
        "no_scope" -> "컴퓨터에서 이 작업의 실행 범위를 초기화한 뒤 새로 시작해 주세요."
        "unsupported" -> "컴퓨터에서 이 작업을 직접 이어 하거나, 다른 프로바이더로 새로 시작해 주세요."
        "needs_interactive_session" -> "컴퓨터에서 이 작업을 직접 이어 하거나, 프로젝트 권한과 권한 상한 설정을 확인해 주세요."
        "provider_not_locked" -> "컴퓨터에서 이 프로바이더의 설치 상태와 잠금 목록을 확인해 주세요."
        "backed_off" -> "기다리면 자동으로 다시 시도합니다. 계속되면 컴퓨터에서 이 작업을 확인해 주세요."
        "stalled" -> "컴퓨터에서 이 작업을 확인한 뒤 '다시 붙이기'를 눌러 주세요."
        else -> "컴퓨터에서 이 작업의 상태를 확인해 주세요."
    }

    private fun clock(until: String?, zone: ZoneId): String? =
        DeskMappers.parseInstantMs(until)?.let {
            DateTimeFormatter.ofPattern("HH:mm", Locale.KOREA).format(Instant.ofEpochMilli(it).atZone(zone))
        }
}
