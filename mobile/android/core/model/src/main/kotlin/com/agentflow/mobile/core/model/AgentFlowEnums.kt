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
    QUEUED("대기 중", CardGlyph.DOUBLE_SQUARE, StatusTone.IDLE),
    WORKING("실행 중", CardGlyph.OPEN_ARC, StatusTone.RUNNING),
    NEEDS_YOU("사람 승인", CardGlyph.EXCLAMATION_CIRCLE, StatusTone.NEEDS),
    BLOCKED("막힘", CardGlyph.HORIZONTAL_BAR_CIRCLE, StatusTone.FAILED),
    PAUSED("일시정지", CardGlyph.DOUBLE_VERTICAL_BAR, StatusTone.FAILED),
    READY_TO_MERGE("머지 준비", CardGlyph.CHECK_CIRCLE, StatusTone.DONE),
    PR_OPEN("PR 열림", CardGlyph.BRANCH_LINE, StatusTone.HUMAN),
    MERGED("머지됨", CardGlyph.MERGE_ARROW, StatusTone.MERGED),
    ABORTING("중단 처리 중", CardGlyph.DASHED_CIRCLE, StatusTone.REFUSAL),
    CANCELLED("취소됨", CardGlyph.CROSS_CIRCLE, StatusTone.IDLE),
    IDLE("쉬는 중", CardGlyph.SOLID_DOT, StatusTone.DONE),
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

enum class BotCharacterState(val labelKo: String, val tone: StatusTone) {
    WORKING("실행 중", StatusTone.RUNNING),
    NEEDS_YOU("사람 승인", StatusTone.NEEDS),
    BLOCKED("막힘", StatusTone.FAILED),
    HUMAN_CONTROL("사람이 조작 중 · 봇 관측 차단", StatusTone.HUMAN),
    PAUSED("일시정지", StatusTone.FAILED),
    READY_TO_MERGE("머지 준비", StatusTone.DONE),
    CANCELLED("종료됨", StatusTone.IDLE),
    ESTOPPED("전체 정지", StatusTone.FAILED),
    IDLE("쉬는 중", StatusTone.DONE),
}

enum class ApprovalMode(val labelKo: String, val descriptionKo: String) {
    ASK_EVERY_TIME("매번 확인", "일반 대화와 안전한 조회는 바로 진행하고, 쓰기·전송·작업 맡기기는 행동마다 확인합니다."),
    AUTO_REVIEW("위험할 때만 확인", "호스트 정책에 따라 안전한 행동은 진행하고 위험한 행동은 확인 카드를 띄웁니다."),
    DO_NOT_ASK("바로 실행", "사전 허용한 범위는 확인을 생략하되 결제·영구 삭제·작업 맡기기 확인은 유지합니다."),
}

object PrimaryUiLabels {
    const val VERIFIED_DONE = "완료·검증됨"
    const val READY_TO_MERGE = "머지 준비"
    const val PENDING_VERIFICATION = "변경 검증 대기"
    const val OPEN_REPORT = "보고서 열기"
    const val NEEDS_CONFIRMATION = "확인 필요"
    val APPROVAL_MODES_SUMMARY: String = ApprovalMode.entries.joinToString(" / ") { it.labelKo }

    fun verificationLabel(verified: Boolean?): String = when (verified) {
        true -> VERIFIED_DONE
        false, null -> PENDING_VERIFICATION
    }

    fun actionOpLabelKo(op: String, fallbackLabel: String? = null): String {
        val cleanedFallback = fallbackLabel?.trim()?.takeIf { it.isNotEmpty() }
        return when (op.trim().lowercase()) {
            "approve" -> "승인"
            "reject", "deny" -> "거절"
            "merge" -> "머지"
            "retry" -> "다시 시도"
            "resume" -> "다시 켜기"
            "pause" -> "멈춤"
            "cancel", "abort", "stop" -> "작업 끝내기"
            "open_report", "report", "deliverable" -> OPEN_REPORT
            else -> cleanedFallback ?: "조치 실행"
        }
    }

    fun notificationKindLabelKo(kind: String): String = when (kind.trim().lowercase()) {
        "approval" -> NEEDS_CONFIRMATION
        "question" -> "질문"
        "conflict" -> "충돌"
        "spec_approval" -> "명세 확인"
        "triage" -> "분류 필요"
        "setup_change" -> "설정 변경"
        "pr_review" -> "PR 검토"
        "run_failed" -> "작업 실패"
        "attach_failed" -> "연결 실패"
        "attach_stalled" -> "워커 연결 멈춤"
        "cleanup_failed" -> "정리 실패"
        else -> "알림"
    }

    fun botRoleLabelKo(role: String): String = when (role.trim().lowercase()) {
        "worker", "general", "" -> "작업 봇"
        "coordinator", "coding_coordinator" -> "코딩 봇"
        "codebase-gardener", "codebase_gardener", "gardener" -> "프로젝트 개선"
        "research" -> "리서치 봇"
        "finance" -> "정산 봇"
        "ops" -> "운영 봇"
        else -> role.trim()
    }

    fun mobileScopeLabelKo(scope: String): String = when (scope.trim().lowercase()) {
        "mobile:readonly", "readonly" -> "보기만"
        "mobile:standard", "standard", "" -> "승인·검토"
        "qa:node" -> "QA 노드"
        "desktop:attach" -> "데스크톱 연결"
        else -> "보기만"
    }

    fun pairingPermissionKo(scope: String?): String =
        if (PairingSas.normalizeScope(scope?.trim()) == PairingSas.READONLY_SCOPE) "읽기 전용" else "표준 접근 · 조회·승인"
}

@Serializable
enum class WaitingKind(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    NONE("none", "없음", StatusTone.IDLE),
    HUMAN("human", "사람", StatusTone.NEEDS),
    PROVIDER_BACKOFF("provider_backoff", "프로바이더 한도", StatusTone.RUNNING),
    CI("ci", "CI", StatusTone.RUNNING),
    CONTROLLER("controller", "컨트롤러", StatusTone.REFUSAL);

    companion object {
        fun fromWire(raw: String?): WaitingKind {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: NONE
        }
    }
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
        fun fromSeed(seed: String): AgentHueSlot = BotIdentity.of(seed).hue
    }
}

enum class BotSilhouette { CIRCLE, HEX, DROP, TRI, CLOUD, SHIELD, EGG }

data class BotIdentity(val silhouette: BotSilhouette, val hue: AgentHueSlot, val preset: Int = silhouette.ordinal) {
    companion object {
        const val PRESET_COUNT = 16
        const val FALLBACK_PALETTE_LEN = 7
        private const val FNV1A_64_OFFSET_BASIS = 0xcbf29ce484222325UL
        private const val FNV1A_64_PRIME = 0x100000001b3UL
        private const val PRESET_SEED_PREFIX = "preset:"

        fun fnv1a64(value: String): ULong {
            var hash = FNV1A_64_OFFSET_BASIS
            for (byte in value.encodeToByteArray()) {
                hash = hash xor (byte.toUByte().toULong())
                hash *= FNV1A_64_PRIME
            }
            return hash
        }

        fun fallbackPresetIndex(fallbackKey: String, paletteLen: Int = FALLBACK_PALETTE_LEN): Int {
            val len = paletteLen.coerceAtLeast(1)
            return (fnv1a64(fallbackKey) % len.toULong()).toInt()
        }

        private fun parsePresetIndex(avatarSeed: String?, paletteLen: Int): Int? {
            val trimmed = avatarSeed?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            if (!trimmed.startsWith(PRESET_SEED_PREFIX)) return null
            val raw = trimmed.removePrefix(PRESET_SEED_PREFIX).trim().removePrefix("+")
            if (raw.isEmpty() || !raw.all { it in '0'..'9' }) return null
            val index = raw.toULongOrNull() ?: return null
            val len = paletteLen.coerceAtLeast(1).toULong()
            return if (index < PRESET_COUNT.toULong()) index.toInt() else (index % len).toInt()
        }

        fun resolvePreset(
            avatarSeed: String?,
            fallbackKey: String,
            paletteLen: Int = FALLBACK_PALETTE_LEN,
        ): Int = parsePresetIndex(avatarSeed, paletteLen) ?: fallbackPresetIndex(fallbackKey, paletteLen)

        fun resolveSeed(avatarSeed: String?, fallbackKey: String): String {
            val trimmed = avatarSeed?.trim()?.takeIf { it.isNotEmpty() }
            return if (parsePresetIndex(trimmed, FALLBACK_PALETTE_LEN) != null) trimmed!! else fallbackKey
        }

        fun of(seed: String): BotIdentity {
            val preset = resolvePreset(seed, seed, FALLBACK_PALETTE_LEN)
            val index = preset % BotSilhouette.entries.size
            return BotIdentity(BotSilhouette.entries[index], AgentHueSlot.entries[index], preset)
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

    /** Short Korean name used in notification bodies and approval copy. */
    val kindLabelKo: String
        get() = when (this) {
            READ_LOCAL, READ_EXTERNAL -> "읽기"
            WRITE_LOCAL -> "로컬 쓰기"
            WRITE_EXTERNAL, SEND -> "외부 전송"
            EXECUTE_LOCAL -> "로컬 실행"
            NETWORK_MUTATE -> "네트워크 변경"
            INSTALL_SKILL -> "스킬 설치"
            FINANCIAL -> "결제"
            DESTRUCTIVE -> "영구 삭제"
            POLICY_CHANGE -> "정책 변경"
            AF_DELEGATE -> "작업 맡기기"
        }

    companion object {
        fun fromWire(raw: String): ActionClass {
            val normalized = raw.trim().lowercase()
            if (normalized == "write_scoped" || normalized == "draft_local") {
                return WRITE_LOCAL
            }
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
    BUSY(3, "잠시 바쁨 — 다른 작업이 진행 중입니다", StatusTone.REFUSAL, true),
    ACCEPTED_CLEANUP_PENDING(4, "접수됐으나 정리·원장 기록이 남았다", StatusTone.NEEDS, false),
    REMOTE_UNREACHABLE(75, "접수 여부 미확인 — 원격 호스트에 닿지 못했습니다", StatusTone.NEEDS, false),
    CONFIG_ERROR(78, "설정 오류", StatusTone.FAILED, false);

    companion object {
        fun fromCode(code: Int): AfExitCode =
            entries.firstOrNull { it.code == code } ?: IO_OR_CORRUPT
    }
}
