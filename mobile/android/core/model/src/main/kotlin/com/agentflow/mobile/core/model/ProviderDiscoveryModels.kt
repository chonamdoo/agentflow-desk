package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

@Immutable
data class OmittedModelReasonSummary(
    val reason: String,
    val count: Int,
    val samples: ImmutableList<String> = persistentListOf(),
)

@Immutable
data class ProviderDiscoveryInfo(
    val status: String? = null,
    val error: String? = null,
    val failureKind: String? = null,
    val omittedModelCount: Int? = null,
    val omittedModelReasons: ImmutableList<OmittedModelReasonSummary> = persistentListOf(),
    val fetchedAt: String? = null,
)

enum class ProviderDiscoveryNoticeKind {
    NONE,
    AUTH_REQUIRED,
    ALL_OMITTED,
    UNAVAILABLE,
    PARTIAL_OMITTED,
}

@Immutable
data class ProviderDiscoveryNotice(
    val kind: ProviderDiscoveryNoticeKind = ProviderDiscoveryNoticeKind.NONE,
    val titleKo: String = "",
    val lineKo: String = "",
    val detailKo: String? = null,
    val omittedCount: Int = 0,
    val reasons: ImmutableList<OmittedModelReasonSummary> = persistentListOf(),
) {
    val isVisible: Boolean
        get() = kind != ProviderDiscoveryNoticeKind.NONE && lineKo.isNotBlank()

    companion object {
        val NONE = ProviderDiscoveryNotice()
    }
}

object ProviderDiscoveryFormatter {
    private val SAFE_SAMPLE_REGEX = Regex("^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")

    fun selectFresher(
        preferred: ProviderDiscoveryInfo?,
        fallback: ProviderDiscoveryInfo?,
    ): ProviderDiscoveryInfo? {
        if (preferred == null) return fallback
        if (fallback == null) return preferred
        val preferredTs = parseFetchedAtEpochMs(preferred.fetchedAt)
        val fallbackTs = parseFetchedAtEpochMs(fallback.fetchedAt)
        return when {
            preferredTs != null && fallbackTs != null ->
                if (fallbackTs > preferredTs) fallback else preferred
            preferredTs == null && fallbackTs != null -> fallback
            else -> preferred
        }
    }

    private fun parseFetchedAtEpochMs(raw: String?): Long? {
        val trimmed = raw?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return runCatching { java.time.Instant.parse(trimmed).toEpochMilli() }.getOrNull()
    }

    fun sanitizeSamples(rawSamples: List<String>?): List<String> =
        rawSamples.orEmpty()
            .asSequence()
            .map { it.trim() }
            .filter { isSafeSample(it) }
            .distinct()
            .take(3)
            .toList()

    fun isSafeSample(value: String): Boolean {
        if (value.isEmpty() || value.length > 64) return false
        if (!SAFE_SAMPLE_REGEX.matches(value)) return false
        if (value.endsWith('.') || value.contains("..")) return false
        return true
    }

    fun localizeReasonKo(reason: String): String = when (reason.trim().lowercase()) {
        "invalid_entry" -> "형식 오류"
        "empty_id" -> "ID 비어 있음"
        "invalid_id" -> "허용되지 않은 ID"
        "duplicate_id" -> "중복 ID"
        "unsupported_model" -> "미지원 모델"
        "policy_blocked" -> "정책·상한 제외"
        else -> "기타 사유"
    }

    fun localizeErrorKo(error: String?): String? {
        val trimmed = error?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return when (trimmed) {
            "Authentication required" -> "로그인이 필요해요"
            "Provider CLI timed out" -> "모델 목록 조회 시간이 초과됐어요"
            "Provider CLI unavailable" -> "프로바이더 CLI를 찾을 수 없어요"
            "All discovered models were filtered" -> "불러온 모델이 모두 목록에서 제외됐어요"
            "Model discovery failed" -> "모델 목록을 불러오지 못했어요"
            else -> trimmed
        }
    }

    fun formatReasonsDetailKo(reasons: List<OmittedModelReasonSummary>): String? {
        val parts = reasons
            .filter { it.count > 0 }
            .map { item ->
                val label = localizeReasonKo(item.reason)
                val samples = sanitizeSamples(item.samples)
                val sampleSuffix = if (samples.isNotEmpty()) " (${samples.joinToString(", ")})" else ""
                "$label ${item.count}건$sampleSuffix"
            }
        return parts.takeIf { it.isNotEmpty() }?.joinToString(" · ")
    }

    fun resolveNotice(info: ProviderDiscoveryInfo?): ProviderDiscoveryNotice {
        if (info == null) return ProviderDiscoveryNotice.NONE
        val status = info.status?.trim()?.lowercase().orEmpty()
        val failureKind = info.failureKind?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }
        val rawError = info.error?.trim()?.takeIf { it.isNotEmpty() }

        if (status == "failed") {
            if (failureKind == "auth_required" || rawError == "Authentication required") {
                return ProviderDiscoveryNotice(
                    kind = ProviderDiscoveryNoticeKind.AUTH_REQUIRED,
                    titleKo = "로그인 필요",
                    lineKo = "로그인이 필요해요 · 컴퓨터에서 로그인한 뒤 다시 불러와 주세요",
                    detailKo = "이 프로바이더의 모델 목록을 불러오려면 먼저 로그인해 주세요.",
                )
            }
            if (failureKind == "all_omitted" || rawError == "All discovered models were filtered") {
                val reasons = info.omittedModelReasons.filter { it.count > 0 }
                val count = (info.omittedModelCount ?: 0).coerceAtLeast(reasons.sumOf { it.count })
                val reasonsText = formatReasonsDetailKo(reasons)
                val title = if (count > 0) {
                    "불러온 모델 ${count}개가 모두 제외됐어요"
                } else {
                    "불러온 모델이 모두 제외됐어요"
                }
                val line = if (reasonsText != null) "$title · $reasonsText" else title
                return ProviderDiscoveryNotice(
                    kind = ProviderDiscoveryNoticeKind.ALL_OMITTED,
                    titleKo = title,
                    lineKo = line,
                    detailKo = reasonsText ?: "표시할 수 있는 유효한 모델이 없어요.",
                    omittedCount = count,
                    reasons = kotlinx.collections.immutable.persistentListOf<OmittedModelReasonSummary>().builder().apply {
                        addAll(reasons)
                    }.build(),
                )
            }
            val title = when (rawError) {
                "Provider CLI unavailable" -> "프로바이더 CLI를 찾을 수 없어요"
                "Provider CLI timed out" -> "모델 조회 시간 초과"
                else -> "모델 목록을 불러오지 못했어요"
            }
            val detail = when (rawError) {
                "Provider CLI unavailable" -> "설치된 프로바이더 CLI를 찾지 못했어요. 초기 설정을 확인해 주세요."
                "Provider CLI timed out" -> "프로바이더 CLI 응답이 시간 안에 오지 않았어요. 다시 불러오기를 시도해 주세요."
                "Model discovery failed" -> "잠시 뒤 모델 목록을 다시 불러와 주세요."
                else -> localizeErrorKo(rawError)?.takeIf { it != title } ?: "잠시 뒤 모델 목록을 다시 불러와 주세요."
            }
            return ProviderDiscoveryNotice(
                kind = ProviderDiscoveryNoticeKind.UNAVAILABLE,
                titleKo = title,
                lineKo = title,
                detailKo = detail,
            )
        }

        val reasons = info.omittedModelReasons.filter { it.count > 0 }
        val count = (info.omittedModelCount ?: 0).coerceAtLeast(0)
        if (count <= 0) return ProviderDiscoveryNotice.NONE
        val reasonsText = formatReasonsDetailKo(reasons)
        val title = "목록에서 빠진 모델 ${count}개"
        val line = if (reasonsText != null) "$title · $reasonsText" else title
        return ProviderDiscoveryNotice(
            kind = ProviderDiscoveryNoticeKind.PARTIAL_OMITTED,
            titleKo = title,
            lineKo = line,
            detailKo = reasonsText,
            omittedCount = count,
            reasons = kotlinx.collections.immutable.persistentListOf<OmittedModelReasonSummary>().builder().apply {
                addAll(reasons)
            }.build(),
        )
    }
}
