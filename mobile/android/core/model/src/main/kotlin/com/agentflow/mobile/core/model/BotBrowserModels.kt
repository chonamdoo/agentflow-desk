package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.Serializable

@Serializable
enum class BotBrowserStepKind(
    val wire: String,
    val labelKo: String,
) {
    OPEN("open", "열기"),
    SNAPSHOT("snapshot", "화면 읽기"),
    SCREENSHOT("screenshot", "화면 캡처"),
    EXTRACT("extract", "추출"),
    CLICK("click", "누르기"),
    TYPE("type", "입력"),
    CLOSE("close", "닫기");

    companion object {
        fun fromWire(raw: String?): BotBrowserStepKind {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: OPEN
        }
    }
}

@Serializable
enum class BotBrowserStepStatus(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    RUNNING("running", "실행 중", StatusTone.RUNNING),
    SUCCEEDED("succeeded", "완료", StatusTone.DONE),
    FAILED("failed", "실패", StatusTone.FAILED),
    WAITING_APPROVAL("waiting_approval", "확인 필요", StatusTone.NEEDS),
    BLOCKED_WALL("blocked_wall", "확인 필요", StatusTone.NEEDS);

    companion object {
        fun fromWire(raw: String?): BotBrowserStepStatus {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: RUNNING
        }
    }
}

@Serializable
enum class BotBrowserWallKind(
    val wire: String,
    val labelKo: String,
) {
    INTERSTITIAL("interstitial", "접근 확인"),
    CAPTCHA("captcha", "보안 확인"),
    SIGN_IN("sign_in", "로그인 필요"),
    TWO_FACTOR("two_factor", "2단계 인증");

    companion object {
        fun fromWire(raw: String?): BotBrowserWallKind {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: CAPTCHA
        }
    }
}

@Immutable
@Serializable
data class BotBrowserCapabilityState(
    val readEnabled: Boolean = false,
    val interactEnabled: Boolean = false,
    val dedicatedProfile: Boolean = false,
    val supportsLocalAndCloud: Boolean = true,
) {
    val capabilityPillKo: String
        get() = when {
            !readEnabled -> "내장 브라우저 꺼짐"
            interactEnabled -> "내장 브라우저 · 조작 포함 (매번 확인)"
            else -> "내장 브라우저 · 읽기 전용"
        }

    val availabilityPillKo: String
        get() = "로컬 · 클라우드 지원"
}

@Immutable
@Serializable
data class BotBrowserStep(
    val stepId: String,
    val kind: BotBrowserStepKind,
    val url: String,
    val origin: String,
    val title: String? = null,
    val status: BotBrowserStepStatus,
    val summary: String? = null,
    val artifactId: String? = null,
    val wallKind: BotBrowserWallKind? = null,
    val atEpochMs: Long = 0L,
)

@Immutable
@Serializable
data class BotBrowserScreenshot(
    val artifactId: String,
    val url: String,
    val origin: String,
    val width: Int = 0,
    val height: Int = 0,
    val redacted: Boolean = false,
    val capturedAtEpochMs: Long = 0L,
)

@Immutable
@Serializable
data class BotBrowserWallAlert(
    val botId: String,
    val runId: String? = null,
    val wallKind: BotBrowserWallKind,
    val url: String,
    val origin: String,
    val siteEtld1: String,
    val signal: String,
    val artifactId: String? = null,
    val message: String,
    val atEpochMs: Long = 0L,
) {
    val headlineKo: String
        get() = HEADLINE_KO

    companion object {
        const val HEADLINE_KO = "보안 확인이 필요해 브라우저 작업을 멈췄습니다"
        const val GUIDE_KO =
            "봇은 비밀번호를 입력하거나 보안 확인을 건너뛰지 않아요. " +
                "로그인한 뒤 이 일을 이어서 하는 기능은 없어요. 작업 끝내기는 완료로, 그만두기는 취소로 남아요."
        const val FINISH_LABEL_KO = "작업 끝내기"
        const val ABORT_LABEL_KO = "그만두기"
        const val LATER_LABEL_KO = "나중에"
    }
}

@Immutable
data class BotBrowserActivityState(
    val botId: String = "",
    val runId: String? = null,
    val capability: BotBrowserCapabilityState = BotBrowserCapabilityState(),
    val currentUrl: String? = null,
    val verifiedOrigin: String? = null,
    val pageTitle: String? = null,
    val latestScreenshot: BotBrowserScreenshot? = null,
    val steps: ImmutableList<BotBrowserStep> = persistentListOf(),
    val untrustedExtracts: ImmutableList<String> = persistentListOf(),
    val activeWall: BotBrowserWallAlert? = null,
    val updatedAtEpochMs: Long = 0L,
) {
    val hasActivity: Boolean
        get() = steps.isNotEmpty() || latestScreenshot != null || activeWall != null || !currentUrl.isNullOrBlank()
}
