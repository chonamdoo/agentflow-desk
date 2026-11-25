package com.agentflow.mobile.core.model

import kotlinx.serialization.Serializable

enum class CardGlyph {
    DOUBLE_SQUARE,
    OPEN_ARC,
    EXCLAMATION_CIRCLE,
    HORIZONTAL_BAR_CIRCLE,
    DOUBLE_VERTICAL_BAR,
    CHECK_CIRCLE,
    BRANCH_LINE,
    MERGE_ARROW,
    DASHED_CIRCLE,
    CROSS_CIRCLE,
    SOLID_DOT,
}

enum class StatusTone {
    IDLE,
    RUNNING,
    NEEDS,
    FAILED,
    DONE,
    HUMAN,
    MERGED,
    REFUSAL,
    SEALED,
    TAINT,
}

@Serializable
enum class CardState(
    val labelKo: String,
    val glyph: CardGlyph,
    val tone: StatusTone,
) {
    QUEUED("대기열", CardGlyph.DOUBLE_SQUARE, StatusTone.IDLE),
    WORKING("작동 중", CardGlyph.OPEN_ARC, StatusTone.RUNNING),
    NEEDS_YOU("당신 차례", CardGlyph.EXCLAMATION_CIRCLE, StatusTone.NEEDS),
    BLOCKED("막힘", CardGlyph.HORIZONTAL_BAR_CIRCLE, StatusTone.FAILED),
    PAUSED("일시정지", CardGlyph.DOUBLE_VERTICAL_BAR, StatusTone.IDLE),
    READY_TO_MERGE("병합 준비", CardGlyph.CHECK_CIRCLE, StatusTone.DONE),
    PR_OPEN("PR 열림", CardGlyph.BRANCH_LINE, StatusTone.HUMAN),
    MERGED("병합됨", CardGlyph.MERGE_ARROW, StatusTone.MERGED),
    ABORTING("취소 접수 · 정리 중", CardGlyph.DASHED_CIRCLE, StatusTone.REFUSAL),
    CANCELLED("취소됨", CardGlyph.CROSS_CIRCLE, StatusTone.IDLE),
    IDLE("유휴", CardGlyph.SOLID_DOT, StatusTone.IDLE),
}

@Serializable
enum class BotRunState {
    QUEUED,
    STARTING,
    RUNNING,
    WAITING_APPROVAL,
    NEEDS_YOU,
    WAITING_HUMAN_WALL,
    HUMAN_CONTROL,
    PAUSED,
    VERIFYING,
    READY_TO_MERGE,
    COMPLETED,
    FAILED,
    CANCELLED,
    ESTOPPED,
}

enum class BotCharacterState(val tone: StatusTone) {
    WORKING(StatusTone.RUNNING),
    NEEDS_YOU(StatusTone.NEEDS),
    BLOCKED(StatusTone.FAILED),
    HUMAN_CONTROL(StatusTone.HUMAN),
    PAUSED(StatusTone.IDLE),
    DONE(StatusTone.DONE),
    QUEUED(StatusTone.IDLE),
    ERROR(StatusTone.FAILED),
    IDLE(StatusTone.IDLE),
}

enum class AgentHueSlot {
    SLOT_1,
    SLOT_2,
    SLOT_3,
    SLOT_4,
    SLOT_5,
    SLOT_6,
    SLOT_7;

    companion object {
        fun fromSeed(seed: String): AgentHueSlot {
            val hash = seed.fold(0) { acc, ch -> (acc * 31 + ch.code) and 0x7FFFFFFF }
            return entries[hash % entries.size]
        }
    }
}

@Serializable
enum class ActionClass(
    val wireName: String,
    val isSideEffect: Boolean,
    val requiresBiometric: Boolean,
    val allowsAlwaysPromotion: Boolean,
) {
    READ_LOCAL("read_local", false, false, true),
    READ_EXTERNAL("read_external", false, false, true),
    WRITE_LOCAL("write_local", true, false, true),
    WRITE_EXTERNAL("write_external", true, false, true),
    SEND("send", true, false, true),
    EXECUTE_LOCAL("execute_local", true, false, true),
    NETWORK_MUTATE("network_mutate", true, false, true),
    INSTALL_SKILL("install_skill", true, false, false),
    FINANCIAL("financial", true, true, false),
    DESTRUCTIVE("destructive", true, true, false),
    POLICY_CHANGE("policy_change", true, true, false),
    AF_DELEGATE("af_delegate", false, false, false);

    companion object {
        fun fromWire(raw: String): ActionClass {
            val normalized = raw.trim().lowercase()
            return entries.firstOrNull { it.wireName == normalized } ?: WRITE_EXTERNAL
        }
    }
}

enum class AfExitCode(
    val code: Int,
    val labelKo: String,
    val tone: StatusTone,
    val isRefusal: Boolean,
) {
    OK(0, "요청한 일을 했다", StatusTone.DONE, false),
    IO_OR_CORRUPT(1, "오류(입출력·손상)", StatusTone.FAILED, false),
    REFUSED(2, "거부 — 요청한 일은 하지 않았다", StatusTone.REFUSAL, true),
    BUSY(3, "바쁨 — 기한 안에 lock을 못 잡았다", StatusTone.REFUSAL, true),
    ACCEPTED_CLEANUP_PENDING(4, "접수됐으나 정리·원장 기록이 남았다", StatusTone.NEEDS, false),
    CONFIG_ERROR(78, "설정 오류", StatusTone.FAILED, false);

    companion object {
        fun fromCode(code: Int): AfExitCode =
            entries.firstOrNull { it.code == code } ?: IO_OR_CORRUPT
    }
}
