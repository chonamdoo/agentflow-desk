package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.URI
import java.util.Locale
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.ImmutableSet
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableSet
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.*

object DecisionCardCopy {
    const val EVIDENCE_HEADER_NOTICE = "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인"
    const val MISSING_EVIDENCE_LABEL = "근거 미제시"
    const val IMPACT_LABEL = "영향 범위"
    const val PROS_LABEL = "장점"
    const val CONS_LABEL = "단점"
    const val RECOMMENDATION_BADGE = "추천"
    const val UNVERIFIED_HEADER = "[미확인]"
    const val SPLIT_CHOICE_BADGE = "교차 확인 선택"
    const val CODE_INVALID_EVIDENCE = "(근거 형식 오류)"
    const val CODE_FILE_NOT_FOUND = "(파일 없음)"
    const val CODE_LINE_OUT_OF_RANGE = "(줄 범위 밖)"
    const val CODE_QUOTE_NOT_FOUND = "(대화에 없음)"
    const val VOTE_REF_CONVERSATION = "대화 인용"
    const val VOTE_REF_PURGED = "삭제된 인용"
    const val CODE_OPTION_MISMATCH = "(추천 대상 옵션 없음)"
    const val CODE_EVIDENCE_REJECTED = "(근거 구조 오류로 전체 제외)"
    fun groundingSkippedLabel(count: Int): String = "검사 생략 ${count}건"
    val FORBIDDEN_WORDS: List<String> = listOf("확신", "정답")
    val FORBIDDEN_TITLE_PHRASES: List<String> = listOf("nara 검증 요약", "agentflow 검증 요약", "actiondescriptor")

    fun overflowLabel(count: Int): String = "외 ${count}건"
    fun evidenceCheckSummary(verified: Int, failed: Int): String = listOfNotNull(
        verified.takeIf { it > 0 }?.let { "파일 확인 ${it}건" },
        failed.takeIf { it > 0 }?.let { "파일 불일치 ${it}건" },
    ).joinToString(" · ")

    fun allStaticLabels(): List<String> = listOf(
        EVIDENCE_HEADER_NOTICE, MISSING_EVIDENCE_LABEL, IMPACT_LABEL, PROS_LABEL, CONS_LABEL,
        RECOMMENDATION_BADGE, UNVERIFIED_HEADER, SPLIT_CHOICE_BADGE, "파일 확인", "파일 불일치",
        CODE_INVALID_EVIDENCE, CODE_FILE_NOT_FOUND, CODE_LINE_OUT_OF_RANGE, CODE_QUOTE_NOT_FOUND, VOTE_REF_CONVERSATION, VOTE_REF_PURGED, CODE_OPTION_MISMATCH, CODE_EVIDENCE_REJECTED, "제안자", "재질의 확인", "확인자",
    ) + DecisionEvidenceKind.entries.map { it.chipLabelKo } +
        TriangulationOutcome.entries.map { it.labelKo } + TriangulationIndependence.entries.map { it.labelKo }
}

enum class DecisionEvidenceKind(val wire: String, val chipLabelKo: String) {
    FILE_LINE("file_line", "파일"), COMMAND_OUTPUT("command_output", "명령"),
    MEASURED_VALUE("measured_value", "실측"), LINK("link", "링크"), CONVERSATION_REF("conversation_ref", "대화");

    companion object {
        fun fromWire(raw: String?): DecisionEvidenceKind? = entries.firstOrNull { it.wire == raw }
    }
}

@Immutable
@Serializable
data class DecisionEvidenceItem(
    val kind: String = "", val path: String? = null, val line: Int? = null, val lineEnd: Int? = null,
    val command: String? = null, val output: String? = null, val metric: String? = null, val value: String? = null,
    val url: String? = null, val title: String? = null, val note: String? = null,
    val quote: String? = null, val messageId: String? = null,
) {
    val parsedKind: DecisionEvidenceKind? get() = DecisionEvidenceKind.fromWire(kind)
    val chipLabel: String get() = parsedKind?.chipLabelKo ?: DecisionEvidenceSanitizer.cleanText(kind).ifBlank { "근거" }
    val safeLinkUrl: String? get() = if (parsedKind == DecisionEvidenceKind.LINK) url?.let(DecisionEvidenceSanitizer::safeExternalUrl) else null
}

@Immutable
@Serializable
data class DecisionEvidenceClaim(val text: String = "", val evidence: ImmutableList<DecisionEvidenceItem> = persistentListOf())

@Immutable
@Serializable
data class DecisionOptionClaims(
    val impact: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val pros: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
    val cons: ImmutableList<DecisionEvidenceClaim> = persistentListOf(),
) {
    val isEmpty: Boolean get() = impact.isEmpty() && pros.isEmpty() && cons.isEmpty()
}

@Immutable
@Serializable
data class DecisionRecommendation(val optionId: String = "", val reason: String = "", val evidence: ImmutableList<DecisionEvidenceItem> = persistentListOf())

@Immutable
@Serializable
data class DecisionUnverifiedItem(
    val text: String = "", val optionId: String? = null, val field: String? = null,
    val origin: String = "agent", val code: String? = null,
) {
    val fieldLabelKo: String?
        get() = when (this.field?.trim()?.lowercase(Locale.ROOT)) {
            "impact" -> DecisionCardCopy.IMPACT_LABEL
            "pros" -> DecisionCardCopy.PROS_LABEL
            "cons" -> DecisionCardCopy.CONS_LABEL
            "recommendation" -> DecisionCardCopy.RECOMMENDATION_BADGE
            else -> null
        }
    val codeNoteKo: String?
        get() = when (code?.trim()?.lowercase(Locale.ROOT)) {
            "invalid_evidence" -> DecisionCardCopy.CODE_INVALID_EVIDENCE
            "file_not_found" -> DecisionCardCopy.CODE_FILE_NOT_FOUND
            "line_out_of_range" -> DecisionCardCopy.CODE_LINE_OUT_OF_RANGE
            "quote_not_found" -> DecisionCardCopy.CODE_QUOTE_NOT_FOUND
            "option_mismatch" -> DecisionCardCopy.CODE_OPTION_MISMATCH
            "evidence_rejected" -> DecisionCardCopy.CODE_EVIDENCE_REJECTED
            else -> null
        }
}

@Serializable
enum class TriangulationOutcome(val wire: String, val labelKo: String) {
    AGREE("agree", "합의"), SPLIT("split", "갈림"), ABSTAIN("abstain", "교차 확인 실패");

    val isAgreement: Boolean get() = this == AGREE
    companion object {
        fun fromWire(raw: String?): TriangulationOutcome? = entries.firstOrNull { it.wire == raw }
    }
}

@Serializable
enum class TriangulationIndependence(val wire: String, val labelKo: String) {
    CROSS_PROVIDER("cross_provider", "다른 프로바이더 확인"), SAME_PROVIDER("same_provider", "같은 프로바이더 확인");

    companion object {
        fun fromWire(raw: String?): TriangulationIndependence? = entries.firstOrNull { it.wire == raw }
    }
}

@Immutable
@Serializable
data class TriangulationVote(
    val source: String = "", val optionId: String = "", val reason: String = "", val evidenceRefs: ImmutableList<String> = persistentListOf(),
) {
    val sourceLabelKo: String
        get() = when {
            source == "proposer" -> "제안자"
            source == "paraphrase" -> "재질의 확인"
            source.startsWith("provider:") -> DecisionEvidenceSanitizer.cleanText(source.removePrefix("provider:")).ifBlank { "확인자" }
            else -> DecisionEvidenceSanitizer.cleanText(source).ifBlank { "확인자" }
        }
}

@Immutable
@Serializable
data class TriangulationEvidenceCheck(val verified: ImmutableList<String> = persistentListOf(), val failed: ImmutableList<String> = persistentListOf()) {
    val isEmpty: Boolean get() = verified.isEmpty() && failed.isEmpty()
}

@Immutable
@Serializable
data class DecisionTriangulation(
    val mode: String = "", val independence: String = "", val votes: ImmutableList<TriangulationVote> = persistentListOf(),
    val outcome: String = "", val evidenceCheck: TriangulationEvidenceCheck = TriangulationEvidenceCheck(),
) {
    val parsedOutcome: TriangulationOutcome? get() = TriangulationOutcome.fromWire(outcome)
    val parsedIndependence: TriangulationIndependence? get() = TriangulationIndependence.fromWire(independence)
    val isActiveMode: Boolean get() = mode.isEmpty() || mode == "auto" || mode == "manual"
    val isRenderable: Boolean get() = isActiveMode && parsedOutcome != null
    val splitOptionIds: ImmutableSet<String>
        get() = if (isRenderable && parsedOutcome == TriangulationOutcome.SPLIT) {
            votes.mapNotNull { DecisionEvidenceSanitizer.cleanText(it.optionId).takeIf(String::isNotEmpty) }.toImmutableSet()
        } else {
            persistentSetOf()
        }
    val splitDifferingEvidenceRefs: ImmutableSet<String>
        get() {
            if (!isRenderable || parsedOutcome != TriangulationOutcome.SPLIT || votes.size < 2) return persistentSetOf()
            val refSets = votes.map { v -> DecisionEvidenceSanitizer.displayVoteRefs(v.evidenceRefs).toSet() }
            return refSets.flatten().filter { ref -> refSets.any { ref !in it } }.toImmutableSet()
        }
}

@Immutable
@Serializable
data class DecisionCardEvidence(
    val recommendation: DecisionRecommendation? = null, val unverified: ImmutableList<DecisionUnverifiedItem> = persistentListOf(),
    val unverifiedOverflow: Int = 0, val triangulation: DecisionTriangulation? = null, val groundingSkipped: Int = 0,
) {
    val hasRenderableTriangulation: Boolean get() = triangulation?.isRenderable == true
    val isEmpty: Boolean get() = recommendation == null && unverified.isEmpty() && unverifiedOverflow <= 0 && groundingSkipped <= 0 && !hasRenderableTriangulation
}

enum class RoomCardEvidenceState { LEGACY, MISSING_EVIDENCE, PRESENT }

data class NormalizedStoredDecision(
    val optionClaims: ImmutableList<Pair<String, DecisionOptionClaims>>,
    val blockClaims: DecisionOptionClaims,
    val evidence: DecisionCardEvidence,
)

object DecisionEvidenceSanitizer {
    const val MAX_UNVERIFIED_ITEMS = 24
    const val MAX_EVIDENCE_PATH_CHARS = 256
    const val MAX_EVIDENCE_LINE = 1_000_000
    const val MAX_EVIDENCE_URL_CHARS = 2048
    const val EVIDENCE_OUTPUT_DISPLAY_LINES = 6
    private val localSuffixes = listOf(".localhost", ".local", ".internal", ".ts.net")

    fun isDisallowedControlOrHiddenCodePoint(cp: Int): Boolean =
        Character.isISOControl(cp) || cp == 0x061C || cp in 0x200B..0x200F ||
            cp in 0x2028..0x202E || cp == 0x2060 || cp in 0x2066..0x2069 || cp == 0xFEFF || cp in 0xE0000..0xE007F

    fun hasDisallowedControlOrHiddenChar(raw: String): Boolean = raw.codePoints().anyMatch(::isDisallowedControlOrHiddenCodePoint)

    fun stripUntrustedControlAndBidiChars(value: String, preserveNewlines: Boolean = false): String = buildString(value.length) {
        value.codePoints().forEach { cp ->
            if ((preserveNewlines && (cp == '\n'.code || cp == '\t'.code)) || !isDisallowedControlOrHiddenCodePoint(cp)) appendCodePoint(cp)
        }
    }

    fun cleanText(raw: String?, preserveNewlines: Boolean = false): String =
        raw?.let { stripUntrustedControlAndBidiChars(it, preserveNewlines).trim() }.orEmpty()

    fun voteRefDisplay(raw: String): String = when {
        raw == "conv:purged" -> DecisionCardCopy.VOTE_REF_PURGED
        raw.startsWith("conv:") -> DecisionCardCopy.VOTE_REF_CONVERSATION
        else -> raw
    }

    fun displayVoteRefs(refs: List<String>): List<String> =
        refs.map(::cleanText).filter(String::isNotEmpty).map(::voteRefDisplay).distinct()

    fun cleanId(raw: String?): String =
        raw?.let { stripUntrustedControlAndBidiChars(it, false).trim(::isRustWhitespace) }.orEmpty()

    fun containsForbiddenTitlePhrase(text: String): Boolean =
        DecisionCardCopy.FORBIDDEN_TITLE_PHRASES.any { cleanText(text).lowercase(Locale.ROOT).contains(it) }

    fun validateFileLinePath(raw: String): String? {
        if (hasDisallowedControlOrHiddenChar(raw)) return null
        val t = raw.trim()
        if (t.isEmpty() || t.codePointCount(0, t.length) > MAX_EVIDENCE_PATH_CHARS) return null
        if (t.startsWith("/") || t.startsWith("~") || t.startsWith("\\") || t.contains("://")) return null
        if (t.length >= 2 && t[0].code in 'A'.code..'z'.code && t[0].isLetter() && t[1] == ':') return null
        return if (t.split('/', '\\').any { it == ".." }) null else t
    }

    fun safeExternalUrl(raw: String): String? {
        if (hasDisallowedControlOrHiddenChar(raw)) return null
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed.length > MAX_EVIDENCE_URL_CHARS) return null
        val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return null
        if (scheme != "http" && scheme != "https") return null
        if (!uri.rawUserInfo.isNullOrEmpty() || uri.rawAuthority.orEmpty().contains('@')) return null
        val host = uri.host?.takeIf(String::isNotBlank) ?: return null
        return if (isForbiddenHost(host)) null else trimmed
    }

    fun isValidStoredEvidenceItem(item: DecisionEvidenceItem): Boolean {
        val rawKind = item.kind
        if (rawKind.isEmpty() || rawKind != cleanText(rawKind)) return false
        return when (DecisionEvidenceKind.fromWire(rawKind)) {
            DecisionEvidenceKind.FILE_LINE -> {
                val line = item.line ?: return false
                item.path?.let(::validateFileLinePath) != null && line in 1..MAX_EVIDENCE_LINE &&
                    (item.lineEnd == null || item.lineEnd in line..MAX_EVIDENCE_LINE)
            }
            DecisionEvidenceKind.COMMAND_OUTPUT -> cleanText(item.command).isNotEmpty() && cleanText(item.output, true).isNotEmpty()
            DecisionEvidenceKind.MEASURED_VALUE -> cleanText(item.metric).isNotEmpty() && cleanText(item.value).isNotEmpty()
            DecisionEvidenceKind.LINK -> item.url?.let(::safeExternalUrl) != null
            DecisionEvidenceKind.CONVERSATION_REF -> cleanText(item.quote).isNotEmpty()
            null -> true
        }
    }

    fun formatEvidencePrimaryLine(item: DecisionEvidenceItem): String = when (item.parsedKind) {
        DecisionEvidenceKind.FILE_LINE -> {
            val safePath = cleanText(item.path)
            when {
                item.line != null && item.lineEnd != null && item.lineEnd > item.line -> "$safePath:${item.line}-${item.lineEnd}"
                item.line != null -> "$safePath:${item.line}"
                else -> safePath
            }
        }
        DecisionEvidenceKind.COMMAND_OUTPUT -> "$ ${cleanText(item.command)}"
        DecisionEvidenceKind.MEASURED_VALUE -> "${cleanText(item.metric)} = ${cleanText(item.value)}"
        DecisionEvidenceKind.LINK -> cleanText(item.title).ifEmpty { item.safeLinkUrl ?: cleanText(item.url) }
        DecisionEvidenceKind.CONVERSATION_REF -> formatConversationQuote(cleanText(item.quote))
        null -> cleanText(item.note).ifEmpty { cleanText(item.kind) }
    }

    private const val MAX_QUOTE_CHIP_SCALARS = 80

    private fun formatConversationQuote(quote: String): String {
        val scalars = quote.codePointCount(0, quote.length)
        val shown = if (scalars > MAX_QUOTE_CHIP_SCALARS) quote.substring(0, quote.offsetByCodePoints(0, MAX_QUOTE_CHIP_SCALARS - 1)) + "…" else quote
        return "“$shown”"
    }

    fun formatCommandOutputLines(rawOutput: String): String {
        val cleaned = cleanText(rawOutput, true).replace("\r\n", "\n").replace('\r', '\n')
        if (cleaned.isEmpty()) return ""
        val lines = cleaned.split('\n')
        return if (lines.size <= EVIDENCE_OUTPUT_DISPLAY_LINES) cleaned else (lines.take(EVIDENCE_OUTPUT_DISPLAY_LINES) + "…").joinToString("\n")
    }

    fun normalizeStoredDecision(
        optionEntries: List<Pair<String, DecisionOptionClaims>>, blockClaims: DecisionOptionClaims, rawEvidence: DecisionCardEvidence,
    ): NormalizedStoredDecision {
        val validIds = optionEntries.mapNotNull { (id, _) -> cleanText(id).takeIf(String::isNotEmpty) }.toSet()
        val moved = mutableListOf<DecisionUnverifiedItem>()
        val outOptions = optionEntries.map { (optId, c) ->
            val cleanId = cleanText(optId)
            val id = cleanId.takeIf(String::isNotEmpty)
            cleanId to DecisionOptionClaims(filterStoredClaims(c.impact, id, "impact", moved), filterStoredClaims(c.pros, id, "pros", moved), filterStoredClaims(c.cons, id, "cons", moved))
        }.toImmutableList()
        val outBlock = DecisionOptionClaims(filterStoredClaims(blockClaims.impact, null, "impact", moved), filterStoredClaims(blockClaims.pros, null, "pros", moved), filterStoredClaims(blockClaims.cons, null, "cons", moved))
        val cleanedRec = rawEvidence.recommendation?.let { rec ->
            val reason = cleanText(rec.reason); val optId = cleanText(rec.optionId)
            val validEv = rec.evidence.filter(::isValidStoredEvidenceItem).map(::sanitizeEvidenceItem).toImmutableList()
            when {
                reason.isEmpty() || containsForbiddenTitlePhrase(reason) -> null
                optId.isEmpty() || optId !in validIds -> { moved += DecisionUnverifiedItem(reason, null, "recommendation", "host", "option_mismatch"); null }
                validEv.isEmpty() -> { moved += DecisionUnverifiedItem(reason, optId, "recommendation", "host", "no_evidence"); null }
                else -> DecisionRecommendation(optId, reason, validEv)
            }
        }
        val allUnverified = rawEvidence.unverified.mapNotNull { item ->
            val text = cleanText(item.text)
            if (text.isEmpty() || containsForbiddenTitlePhrase(text)) null
            else item.copy(
                text = text,
                optionId = item.optionId?.let(::cleanText)?.ifEmpty { null },
                field = item.field?.let(::cleanText)?.ifEmpty { null },
                origin = cleanText(item.origin).ifEmpty { "agent" },
                code = item.code?.let(::cleanText)?.ifEmpty { null },
            )
        } + moved
        val extra = (allUnverified.size - MAX_UNVERIFIED_ITEMS).coerceAtLeast(0)
        return NormalizedStoredDecision(
            outOptions, outBlock,
            DecisionCardEvidence(cleanedRec, allUnverified.take(MAX_UNVERIFIED_ITEMS).toImmutableList(), rawEvidence.unverifiedOverflow.coerceAtLeast(0) + extra, rawEvidence.triangulation?.let(::sanitizeTriangulation), rawEvidence.groundingSkipped.coerceAtLeast(0)),
        )
    }

    fun normalizeStoredPayload(payload: GenUiPayload, allowOptions: Boolean = true): GenUiPayload {
        if (!payload.hasDecisionEvidence && payload.triangulation == null && payload.recommendation == null && (allowOptions || payload.options.isEmpty())) return payload
        val entries = if (allowOptions) payload.options.map { it.id to it.claims } else emptyList()
        val n = normalizeStoredDecision(entries, payload.blockClaims, payload.decisionEvidence)
        val normalizedOptions = if (allowOptions) {
            payload.options.zip(n.optionClaims) { o, (cleanId, c) ->
                o.copy(id = cleanId.ifEmpty { cleanText(o.id) }, title = cleanText(o.title), subtitle = cleanText(o.subtitle), impact = c.impact, pros = c.pros, cons = c.cons)
            }.toImmutableList()
        } else {
            persistentListOf()
        }
        return payload.copy(
            options = normalizedOptions,
            impact = n.blockClaims.impact, pros = n.blockClaims.pros, cons = n.blockClaims.cons,
            recommendation = n.evidence.recommendation, unverified = n.evidence.unverified,
            unverifiedOverflow = n.evidence.unverifiedOverflow, triangulation = n.evidence.triangulation, groundingSkipped = n.evidence.groundingSkipped,
        )
    }

    private fun filterStoredClaims(claims: List<DecisionEvidenceClaim>, optionId: String?, fieldName: String, moved: MutableList<DecisionUnverifiedItem>): ImmutableList<DecisionEvidenceClaim> =
        claims.mapNotNull { claim ->
            val text = cleanText(claim.text)
            if (text.isEmpty() || containsForbiddenTitlePhrase(text)) return@mapNotNull null
            val validEv = claim.evidence.filter(::isValidStoredEvidenceItem).map(::sanitizeEvidenceItem).toImmutableList()
            if (validEv.isEmpty()) {
                moved += DecisionUnverifiedItem(text, optionId, fieldName, "host", if (claim.evidence.isNotEmpty()) "invalid_evidence" else "no_evidence")
                null
            } else DecisionEvidenceClaim(text, validEv)
        }.toImmutableList()

    private fun sanitizeEvidenceItem(item: DecisionEvidenceItem): DecisionEvidenceItem = item.copy(
        kind = cleanText(item.kind), path = item.path?.let { cleanText(it) },
        command = item.command?.let { cleanText(it) }, output = item.output?.let { cleanText(it, true) },
        metric = item.metric?.let { cleanText(it) }, value = item.value?.let { cleanText(it) },
        url = if (item.parsedKind == DecisionEvidenceKind.LINK) item.url?.let(::safeExternalUrl) else item.url?.let { cleanText(it) },
        title = cleanText(item.title).ifEmpty { null }, note = cleanText(item.note).ifEmpty { null },
        quote = item.quote?.let { cleanText(it) }, messageId = item.messageId?.let { cleanText(it) }?.ifEmpty { null },
    )

    private fun sanitizeTriangulation(raw: DecisionTriangulation): DecisionTriangulation? {
        if (!raw.isActiveMode) return null
        val outcome = TriangulationOutcome.fromWire(raw.outcome) ?: return null
        val votes = raw.votes.mapNotNull { v ->
            val src = when {
                v.source == "proposer" || v.source == "paraphrase" -> v.source
                v.source.startsWith("provider:") -> cleanText(v.source.removePrefix("provider:")).takeIf(String::isNotEmpty)?.let { "provider:$it" }.orEmpty()
                else -> cleanText(v.source).takeUnless { it == "proposer" || it == "paraphrase" || it.startsWith("provider:") }.orEmpty()
            }
            val opt = cleanText(v.optionId); val rsn = cleanText(v.reason)
            val refs = v.evidenceRefs.mapNotNull { cleanText(it).ifEmpty { null } }.toImmutableList()
            if (src.isEmpty() && opt.isEmpty() && rsn.isEmpty() && refs.isEmpty()) null else TriangulationVote(src, opt, rsn, refs)
        }.toImmutableList()
        return DecisionTriangulation(
            raw.mode, TriangulationIndependence.fromWire(raw.independence)?.wire.orEmpty(), votes, outcome.wire,
            TriangulationEvidenceCheck(
                raw.evidenceCheck.verified.mapNotNull { cleanText(it).ifEmpty { null } }.toImmutableList(),
                raw.evidenceCheck.failed.mapNotNull { cleanText(it).ifEmpty { null } }.toImmutableList(),
            ),
        )
    }

    private fun isForbiddenHost(rawHost: String): Boolean {
        val trimmed = rawHost.trim()
        if (trimmed.isEmpty() || trimmed.contains('%')) return true
        if (trimmed.startsWith("[") && trimmed.endsWith("]")) {
            val inner = trimmed.substring(1, trimmed.length - 1)
            if (inner.isEmpty() || !inner.all { it.isDigit() || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.' }) return true
            return runCatching { InetAddress.getByName("[$inner]") }.getOrNull()?.let(::isForbiddenInetAddress) ?: true
        }
        val lower = trimmed.trimEnd('.').lowercase(Locale.ROOT)
        if (lower.isEmpty() || lower == "localhost" || localSuffixes.any { lower.endsWith(it) }) return true
        val parts = lower.split('.')
        val allNumeric = parts.all { p -> p.isNotEmpty() && (p.all(Char::isDigit) || (p.startsWith("0x") && p.length > 2 && p.drop(2).all { it.isDigit() || it in 'a'..'f' })) }
        if (allNumeric) {
            if (parts.size != 4 || parts.any { it.startsWith("0x") || (it.length > 1 && it.startsWith("0")) }) return true
            val o = parts.map { it.toIntOrNull() ?: return true }
            return o.any { it !in 0..255 } || isForbiddenIpv4Bytes(o[0], o[1], o[2])
        }
        return false
    }

    private fun isForbiddenInetAddress(addr: InetAddress): Boolean = when (addr) {
        is Inet4Address -> isForbiddenIpv4Bytes(addr.address[0].toInt() and 0xFF, addr.address[1].toInt() and 0xFF, addr.address[2].toInt() and 0xFF)
        is Inet6Address -> {
            val b = addr.address
            val s = IntArray(8) { i -> ((b[i * 2].toInt() and 0xFF) shl 8) or (b[i * 2 + 1].toInt() and 0xFF) }
            if (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0xFFFF) {
                isForbiddenIpv4Bytes((s[6] ushr 8) and 0xFF, s[6] and 0xFF, (s[7] ushr 8) and 0xFF)
            } else {
                addr.isAnyLocalAddress || addr.isLoopbackAddress || addr.isLinkLocalAddress ||
                    addr.isSiteLocalAddress || addr.isMulticastAddress || (s[0] and 0xFE00) == 0xFC00 ||
                    s[0] == 0x2002 || (s[0] == 0x2001 && (s[1] == 0x0000 || s[1] == 0x0DB8)) ||
                    (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0) ||
                    (s[0] == 0x0064 && s[1] == 0xFF9B && ((s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0) || s[2] == 0x0001))
            }
        }
        else -> true
    }

    private fun isForbiddenIpv4Bytes(b0: Int, b1: Int, b2: Int): Boolean =
        b0 == 0 || b0 == 10 || b0 == 127 || b0 >= 224 || (b0 == 100 && (b1 and 0xC0) == 64) ||
            (b0 == 169 && b1 == 254) || (b0 == 172 && b1 in 16..31) || (b0 == 192 && b1 == 168) ||
            (b0 == 192 && b1 == 0 && (b2 == 0 || b2 == 2)) || (b0 == 198 && (b1 == 18 || b1 == 19)) ||
            (b0 == 198 && b1 == 51 && b2 == 100) || (b0 == 203 && b1 == 0 && b2 == 113)
}

object DecisionEvidenceJsonParser {
    private val strictJson = Json { ignoreUnknownKeys = true }
    private val evidenceTopKeys = listOf("impact", "pros", "cons", "recommendation", "unverified", "unverifiedOverflow", "triangulation", "groundingSkipped")

    fun parseOptionClaims(obj: JsonObject?): DecisionOptionClaims =
        if (obj == null) DecisionOptionClaims() else DecisionOptionClaims(parseClaims(obj["impact"]), parseClaims(obj["pros"]), parseClaims(obj["cons"]))

    fun parseClaims(element: JsonElement?): ImmutableList<DecisionEvidenceClaim> = (element as? JsonArray).orEmpty().mapNotNull { item ->
        val obj = item as? JsonObject ?: return@mapNotNull null
        DecisionEvidenceClaim(obj.str("text") ?: return@mapNotNull null, parseEvidenceItems(obj["evidence"]))
    }.toImmutableList()

    fun parseEvidenceItems(element: JsonElement?): ImmutableList<DecisionEvidenceItem> = (element as? JsonArray).orEmpty().mapNotNull { item ->
        val obj = item as? JsonObject ?: return@mapNotNull null
        val kind = obj.str("kind") ?: return@mapNotNull null
        val isFileLine = DecisionEvidenceKind.fromWire(kind) == DecisionEvidenceKind.FILE_LINE
        val lineElem = obj["line"]
        val parsedLine = when {
            lineElem == null || lineElem is JsonNull -> null
            else -> obj.int("line") ?: if (isFileLine) -1 else null
        }
        val lineEndElem = obj["lineEnd"]
        val parsedLineEnd = when {
            lineEndElem == null || lineEndElem is JsonNull -> null
            else -> obj.int("lineEnd") ?: if (isFileLine) -1 else null
        }
        DecisionEvidenceItem(
            kind, obj.str("path"), parsedLine, parsedLineEnd,
            obj.str("command"), obj.str("output"), obj.str("metric"), obj.str("value"), obj.str("url"), obj.str("title"), obj.str("note"),
            obj.str("quote"), obj.str("messageId"),
        )
    }.toImmutableList()

    fun parseCardEvidence(container: JsonObject?): DecisionCardEvidence = if (container == null) DecisionCardEvidence() else DecisionCardEvidence(
        parseRecommendation(container["recommendation"]), parseUnverified(container["unverified"]),
        container.int("unverifiedOverflow")?.coerceAtLeast(0) ?: 0, parseTriangulation(container["triangulation"]), container.int("groundingSkipped")?.coerceAtLeast(0) ?: 0,
    )

    fun isEmptyObjectJson(raw: String): Boolean =
        raw.trim().takeIf(String::isNotEmpty)?.let { (runCatching { strictJson.parseToJsonElement(it) }.getOrNull() as? JsonObject)?.isEmpty() } == true

    fun parseEvidenceJsonElement(element: JsonElement?): Pair<DecisionCardEvidence, Boolean> {
        val obj = when (element) {
            is JsonObject -> element
            is JsonPrimitive -> element.takeIf { it.isString }?.content?.trim()?.takeIf(String::isNotEmpty)
                ?.let { runCatching { strictJson.parseToJsonElement(it) }.getOrNull() as? JsonObject }
            else -> null
        } ?: return DecisionCardEvidence() to false
        return parseCardEvidence(obj) to obj.isEmpty()
    }

    fun hasAnyEvidenceKey(obj: JsonObject?): Boolean = obj != null && evidenceTopKeys.any { obj.containsKey(it) }

    private fun parseRecommendation(element: JsonElement?): DecisionRecommendation? {
        val obj = element as? JsonObject ?: return null
        return DecisionRecommendation(obj.str("optionId").orEmpty(), obj.str("reason") ?: return null, parseEvidenceItems(obj["evidence"]))
    }

    private fun parseUnverified(element: JsonElement?): ImmutableList<DecisionUnverifiedItem> = (element as? JsonArray).orEmpty().mapNotNull { item ->
        val obj = item as? JsonObject ?: return@mapNotNull null
        DecisionUnverifiedItem(obj.str("text") ?: return@mapNotNull null, obj.str("optionId"), obj.str("field"), obj.str("origin").orEmpty().ifBlank { "agent" }, obj.str("code"))
    }.toImmutableList()

    private fun parseTriangulation(element: JsonElement?): DecisionTriangulation? {
        val obj = element as? JsonObject ?: return null
        val modeElem = obj["mode"]
        val mode = if (modeElem == null || modeElem is JsonNull) "" else obj.str("mode") ?: return null
        if (mode.isNotEmpty() && mode != "auto" && mode != "manual") return null
        val outcome = TriangulationOutcome.fromWire(obj.str("outcome")) ?: return null
        val votes = (obj["votes"] as? JsonArray).orEmpty().mapNotNull { elem ->
            val v = elem as? JsonObject ?: return@mapNotNull null
            TriangulationVote(v.str("source").orEmpty(), v.str("optionId").orEmpty(), v.str("reason").orEmpty(), parseStringList(v["evidenceRefs"]))
        }.toImmutableList()
        val checkObj = obj["evidenceCheck"] as? JsonObject
        return DecisionTriangulation(
            mode, TriangulationIndependence.fromWire(obj.str("independence"))?.wire.orEmpty(), votes, outcome.wire,
            TriangulationEvidenceCheck(parseStringList(checkObj?.get("verified")), parseStringList(checkObj?.get("failed"))),
        )
    }

    private fun parseStringList(element: JsonElement?): ImmutableList<String> =
        (element as? JsonArray).orEmpty().mapNotNull {
            (it as? JsonPrimitive)?.takeIf(JsonPrimitive::isString)?.content?.let { s -> DecisionEvidenceSanitizer.cleanText(s).takeIf(String::isNotEmpty) }
        }.toImmutableList()

    private fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf(JsonPrimitive::isString)?.contentOrNull

    private fun JsonObject.int(key: String): Int? =
        (this[key] as? JsonPrimitive)?.takeUnless(JsonPrimitive::isString)?.let { p ->
            p.intOrNull ?: p.longOrNull?.takeIf { it in Int.MIN_VALUE..Int.MAX_VALUE }?.toInt()
        }
}
