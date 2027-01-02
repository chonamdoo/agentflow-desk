package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.net.URI
import java.time.ZoneId
import java.util.Locale

enum class SessionFlowStepState {
    PENDING,
    RUNNING,
    WAITING,
    FAILED,
    DONE;

    companion object {
        fun fromWire(raw: String?): SessionFlowStepState = when (raw?.trim()?.lowercase(Locale.ROOT)) {
            "done", "completed", "complete", "succeeded", "success" -> DONE
            "running", "active", "in_progress" -> RUNNING
            "waiting", "waiting_human", "needs", "needs_you", "blocked", "paused" -> WAITING
            "failed", "error", "aborted" -> FAILED
            else -> PENDING
        }
    }
}

@Immutable
data class SessionFlowStep(
    val title: String,
    val owner: String = "",
    val state: SessionFlowStepState = SessionFlowStepState.PENDING,
    val id: String = "",
    val ownerKind: String = "",
    val providerId: String = "",
)

@Immutable
data class SessionFlowSnapshot(
    val steps: List<SessionFlowStep> = emptyList(),
    val sessionId: String = "",
    val editable: Boolean = false,
) {
    val shouldRender: Boolean
        get() = steps.size >= 2
}

@Immutable
data class SessionArtifactSummary(
    val id: String,
    val kind: String = "",
    val name: String,
    val mediaType: String = "",
    val sizeBytes: Long = 0L,
    val createdAt: String = "",
    val isExecutable: Boolean = false,
    val sha256: String? = null,
    val projectId: String? = null,
    val sessionId: String? = null,
    val threadId: String? = null,
    val itemId: String? = null,
)

@Immutable
data class ArtifactHtmlPreview(
    val artifactId: String,
    val sessionId: String,
    val itemId: String,
    val title: String,
    val rawSource: String,
    val htmlPreview: HtmlResultPreview,
)

class SessionHtmlPreviewError(
    val httpStatus: Int? = null,
    val errorCode: String? = null,
    message: String,
) : IllegalStateException(message)

object SessionHtmlArtifacts {
    const val SCHEMA_VERSION = "afdesk.html-preview/1"
    const val MAX_PREVIEW_BYTES = 524_288
    private val turnResultIdRegex = Regex("^tres-[a-f0-9]{64}$")
    private val sha256HexRegex = Regex("^[a-f0-9]{64}$")

    fun normalizeMimeType(raw: String): String =
        raw.substringBefore(';').trim().lowercase(Locale.ROOT)

    fun isAttributedHtmlTurnArtifact(
        artifact: SessionArtifactSummary,
        sessionId: String,
        threadId: String? = null,
        requireThreadId: Boolean = false,
    ): Boolean {
        val targetSessionId = sessionId.trim()
        if (targetSessionId.isEmpty()) return false
        if (!turnResultIdRegex.matches(artifact.id)) return false
        if (artifact.kind != "file") return false
        if (artifact.sessionId != targetSessionId) return false
        val artThreadId = artifact.threadId?.trim().orEmpty()
        if (artThreadId.isEmpty()) return false
        val expectedThreadId = threadId?.trim().orEmpty()
        if (requireThreadId && expectedThreadId.isEmpty()) return false
        if (expectedThreadId.isNotEmpty() && artThreadId != expectedThreadId) return false
        if (artifact.itemId?.trim().isNullOrEmpty()) return false
        if (normalizeMimeType(artifact.mediaType) != "text/html") return false
        val sha = artifact.sha256.orEmpty()
        if (!sha256HexRegex.matches(sha)) return false
        if (SessionOverviewFormatter.isExecutableArtifact(
                name = artifact.name,
                mediaType = artifact.mediaType,
                kind = artifact.kind,
                serverFlag = artifact.isExecutable,
            )
        ) {
            return false
        }
        return true
    }

    fun groupByItemId(
        artifacts: List<SessionArtifactSummary>,
        sessionId: String,
        threadId: String? = null,
        requireThreadId: Boolean = false,
    ): Map<String, List<SessionArtifactSummary>> {
        if (sessionId.isBlank() || artifacts.isEmpty()) return emptyMap()
        val grouped = linkedMapOf<String, MutableList<SessionArtifactSummary>>()
        for (artifact in artifacts) {
            if (!isAttributedHtmlTurnArtifact(artifact, sessionId, threadId, requireThreadId)) continue
            val itemId = artifact.itemId?.trim().orEmpty()
            if (itemId.isEmpty()) continue
            grouped.getOrPut(itemId) { mutableListOf() }.add(artifact)
        }
        return grouped
    }
}

@Immutable
data class SessionArtifactPreview(
    val artifactId: String,
    val name: String,
    val mediaType: String,
    val textContent: String? = null,
    val imageBytes: ByteArray? = null,
    val truncated: Boolean = false,
    val unsupportedReason: String? = null,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is SessionArtifactPreview) return false
        return artifactId == other.artifactId &&
            name == other.name &&
            mediaType == other.mediaType &&
            textContent == other.textContent &&
            imageBytes.contentEquals(other.imageBytes) &&
            truncated == other.truncated &&
            unsupportedReason == other.unsupportedReason
    }

    override fun hashCode(): Int {
        var result = artifactId.hashCode()
        result = 31 * result + name.hashCode()
        result = 31 * result + mediaType.hashCode()
        result = 31 * result + (textContent?.hashCode() ?: 0)
        result = 31 * result + (imageBytes?.contentHashCode() ?: 0)
        result = 31 * result + truncated.hashCode()
        result = 31 * result + (unsupportedReason?.hashCode() ?: 0)
        return result
    }
}

@Immutable
data class SessionGithubIssueSummary(
    val number: Int,
    val url: String = "",
    val title: String = "",
)

@Immutable
data class SessionGithubPrSummary(
    val id: String = "",
    val number: Int,
    val title: String = "",
    val url: String = "",
    val state: String = "",
    val headBranch: String = "",
    val baseBranch: String = "",
)

@Immutable
data class SessionGithubLinks(
    val issue: SessionGithubIssueSummary? = null,
    val pr: SessionGithubPrSummary? = null,
) {
    val count: Int
        get() = (if (issue != null) 1 else 0) + (if (pr != null) 1 else 0)
}

@Immutable
data class SessionDiffSummary(
    val additions: Int = 0,
    val deletions: Int = 0,
    val fileCount: Int = 0,
) {
    val hasChanges: Boolean
        get() = fileCount > 0 || additions > 0 || deletions > 0
}

@Immutable
data class SessionScheduleDraftQuestion(
    val field: String = "schedule",
    val reason: String,
)

@Immutable
data class SessionScheduleDraft(
    val id: String,
    val revision: String,
    val state: String = "ready",
    val title: String,
    val promptMd: String = "",
    val cadenceSummary: String = "",
    val timezone: String = "",
    val nextRunsMs: List<Long> = emptyList(),
    val autonomy: String = "",
    val questions: List<SessionScheduleDraftQuestion> = emptyList(),
) {
    val isReady: Boolean
        get() = state == "ready" &&
            revision.isNotBlank() &&
            autonomy.isNotBlank() &&
            SessionOverviewFormatter.isValidTimezone(timezone) &&
            nextRunsMs.size == 3 &&
            nextRunsMs.all { it > 0L }
}

@Immutable
data class SessionScheduleMutationResult(
    val snapshot: SessionSchedulesSnapshot? = null,
    val noticeTitle: String? = null,
    val noticeMessage: String? = null,
    val isErrorNotice: Boolean = false,
    val reloadFailed: Boolean = false,
    val reloadErrorMessage: String? = null,
)

class SessionScheduleConflictException(
    val errorCode: String,
    val refreshedSnapshot: SessionSchedulesSnapshot?,
    message: String,
) : IllegalStateException(message)

@Immutable
data class SessionScheduleItem(
    val id: String,
    val revision: String,
    val state: String = "active",
    val pauseReason: String? = null,
    val title: String,
    val promptMd: String = "",
    val cadenceSummary: String = "",
    val timezone: String = "",
    val autonomy: String = "",
    val nextRunsMs: List<Long> = emptyList(),
    val allowedActions: Set<String> = emptySet(),
) {
    val isActive: Boolean
        get() = state == "active"

    val isPaused: Boolean
        get() = state == "paused"
}

@Immutable
data class SessionSchedulesSnapshot(
    val revision: String = "",
    val automationsEnabled: Boolean = true,
    val canManage: Boolean = false,
    val accessReason: String? = null,
    val drafts: List<SessionScheduleDraft> = emptyList(),
    val schedules: List<SessionScheduleItem> = emptyList(),
) {
    val activeCount: Int
        get() = schedules.count { it.isActive }

    val openDraftCount: Int
        get() = drafts.count { it.state == "ready" || it.state == "needs_input" }

    val totalCount: Int
        get() = drafts.size + schedules.size
}

@Immutable
data class SessionOverviewData(
    val sessionId: String = "",
    val flow: SessionFlowSnapshot = SessionFlowSnapshot(),
    val artifacts: List<SessionArtifactSummary> = emptyList(),
    val github: SessionGithubLinks = SessionGithubLinks(),
    val diff: SessionDiffSummary? = null,
    val schedules: SessionSchedulesSnapshot = SessionSchedulesSnapshot(),
    val schedulesLoadError: String? = null,
    val artifactsRefreshFailed: Boolean = false,
)

object SessionOverviewFormatter {
    private val executableExtensions = setOf(
        "sh", "command", "app", "bash", "zsh", "csh", "ksh", "fish", "tool", "pkg", "dmg", "mpkg",
        "action", "workflow", "terminal", "scpt", "jar", "exe", "bat", "cmd", "com", "msi", "ps1",
        "vbs", "scr", "appimage", "run", "bin", "deb", "rpm", "apk",
    )

    private val executableKinds = setOf("executable", "binary", "script", "app")

    private val executableMediaTypes = setOf(
        "application/x-executable",
        "application/x-mach-binary",
        "application/x-elf",
        "application/x-dosexec",
        "application/x-msdownload",
        "application/x-sh",
        "application/x-shellscript",
        "text/x-shellscript",
        "text/x-sh",
        "application/x-bat",
        "application/x-msdos-program",
        "application/x-msi",
        "application/x-apple-diskimage",
        "application/vnd.android.package-archive",
        "application/java-archive",
        "application/x-debian-package",
        "application/x-rpm",
        "application/x-csh",
        "application/x-python-code",
    )

    fun isExecutableArtifact(
        name: String,
        mediaType: String = "",
        kind: String = "",
        path: String = "",
        serverFlag: Boolean = false,
    ): Boolean {
        if (serverFlag) return true
        if (kind.trim().lowercase(Locale.ROOT) in executableKinds) return true
        val normalizedMedia = mediaType.substringBefore(';').trim().lowercase(Locale.ROOT)
        if (normalizedMedia in executableMediaTypes) return true
        return isExecutableNameOrPath(name) || isExecutableNameOrPath(path)
    }

    private fun isExecutableNameOrPath(raw: String): Boolean {
        val segments = raw.split('/', '\\').map { it.trimEnd() }.filter { it.isNotEmpty() }
        if (segments.isEmpty()) return false
        val hasAppBundle = segments.any { seg ->
            if (seg == "." || seg == "..") return@any false
            val dot = seg.lastIndexOf('.')
            dot > 0 && seg.substring(dot + 1).equals("app", ignoreCase = true)
        }
        if (hasAppBundle) return true
        val last = segments.last()
        val dot = last.lastIndexOf('.')
        if (dot <= 0 || dot == last.lastIndex) return false
        val ext = last.substring(dot + 1).lowercase(Locale.ROOT)
        return ext in executableExtensions
    }

    fun formatWorkItemsCount(items: List<SessionWorkItem>): String? {
        val liveItems = items.filter { it.status != SessionWorkItemStatus.DROPPED_BY_USER }
        if (liveItems.isEmpty()) return null
        val done = liveItems.count { it.status == SessionWorkItemStatus.VERIFIED_DONE }
        return "$done/${liveItems.size}"
    }

    fun formatWorkItemsRowLabel(items: List<SessionWorkItem>): String? =
        formatWorkItemsCount(items)?.let { "할 일 $it" }

    fun formatDiffSummary(diff: SessionDiffSummary?): String? {
        if (diff == null || !diff.hasChanges) return null
        return "+${diff.additions} −${diff.deletions}"
    }

    fun formatDiffRowLabel(diff: SessionDiffSummary?): String? =
        formatDiffSummary(diff)?.let { "변경 파일 $it" }

    fun formatSchedulesSummary(snapshot: SessionSchedulesSnapshot): String {
        val active = snapshot.activeCount
        val drafts = snapshot.openDraftCount
        val paused = snapshot.schedules.count { it.isPaused }
        return when {
            active > 0 && drafts > 0 -> "${active}개 활성 · 초안 $drafts"
            active > 0 -> "${active}개 활성"
            drafts > 0 -> "초안 $drafts"
            paused > 0 -> "${paused}개 일시정지"
            else -> "없음"
        }
    }

    fun isValidTimezone(raw: String): Boolean {
        val clean = raw.trim()
        if (clean.isEmpty()) return false
        return runCatching {
            ZoneId.of(clean)
            true
        }.getOrDefault(false)
    }

    fun formatScheduleAutonomy(raw: String): String? {
        val clean = raw.trim()
        if (clean.isEmpty()) return null
        val label = autonomyLabelKo(clean) ?: "확인 안 된 권한"
        return "$label ($clean)"
    }

    fun formatScheduleQuestionReason(reason: String): String = when (reason.trim().lowercase(Locale.ROOT)) {
        "missing_cycle" -> "반복 주기를 알려 주세요. (예: 매일, 평일, 매주 월요일, 30분마다)"
        "missing_time" -> "실행할 시각을 알려 주세요. (예: 오전 9시, 14:30)"
        "missing_weekday" -> "반복할 요일을 알려 주세요. (예: 매주 월·수·금)"
        "missing_day" -> "반복할 날짜를 알려 주세요. (예: 매월 15일)"
        "one_time" -> "한 번만 실행하는 요청은 예약할 수 없어요. 반복 주기를 알려 주세요."
        "unsupported_cycle" -> "지원하지 않는 반복 형식이에요. 매일·평일·매주·매월·간격 형식으로 다시 알려 주세요."
        else -> "언제 반복할지 대화에서 다시 알려 주세요."
    }

    fun formatScheduleRunRejectionReason(reason: String?): String {
        val clean = reason?.trim()?.lowercase(Locale.ROOT).orEmpty()
        if (clean.isEmpty()) return "지금은 예약을 실행할 수 없어 건너뛰었어요."
        return when (clean) {
            "turn_running" -> "이미 답변을 만드는 중이라 지금 실행하지 않았어요. 답변이 끝난 뒤 다시 시도해 주세요."
            "automations_paused" -> "전체 자동화가 일시중지 상태라 지금 실행하지 않았어요."
            "limit_resume_waiting" -> "사용 한도 자동 이어 하기가 대기 중이라 지금 실행하지 않았어요."
            "waiting_for_user" -> "사용자 응답이나 승인을 기다리는 중이라 지금 실행하지 않았어요."
            "messages_waiting" -> "먼저 보낼 대기 메시지가 있어 지금 실행하지 않았어요."
            "workspace_busy" -> "같은 작업 폴더에서 다른 작업이 실행 중이라 지금 실행하지 않았어요."
            "missed" -> "예정된 실행 시각이 지나 건너뛰었어요."
            "session_archived" -> "보관된 대화라 지금 실행할 수 없어요."
            "project_archived" -> "보관된 프로젝트라 지금 실행할 수 없어요."
            "host_restored" -> "백업 복원 뒤 멈춘 예약이에요. 다시 켠 뒤 실행해 주세요."
            "schedule_session_not_allowed",
            "pm_conversation",
            "work_conversation",
            "automated_conversation",
            "read_only_conversation",
            -> "이 대화에서는 예약을 실행할 수 없어요."
            "unavailable" -> "설정을 확인하지 못해 지금 실행하지 않았어요. 잠시 후 다시 시도해 주세요."
            "user" -> "일시정지된 예약이에요. 다시 켠 뒤 실행해 주세요."
            else -> knownServerErrorMessageKo(clean) ?: "지금 실행할 수 없어요 ($clean)."
        }
    }

    private val koreanCharRegex = Regex("[가-힣]")

    fun sanitizeScheduleErrorMessage(raw: String?, fallback: String): String {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) return fallback
        if (text.contains("http://", ignoreCase = true) ||
            text.contains("https://", ignoreCase = true) ||
            !koreanCharRegex.containsMatchIn(text)
        ) {
            return fallback
        }
        return text
    }

    fun formatArtifactsCount(artifacts: List<SessionArtifactSummary>): String? {
        if (artifacts.isEmpty()) return null
        return artifacts.size.toString()
    }

    fun formatArtifactsRowLabel(artifacts: List<SessionArtifactSummary>): String? =
        formatArtifactsCount(artifacts)?.let { "결과 $it" }

    fun formatGithubCount(github: SessionGithubLinks): String? {
        if (github.count == 0) return null
        return github.count.toString()
    }

    fun formatGithubRowLabel(github: SessionGithubLinks): String? =
        formatGithubCount(github)?.let { "이슈 · PR $it" }

    fun formatLiveSurfaceLabel(deviceName: String?): String? =
        deviceName?.trim()?.takeIf { it.isNotEmpty() }

    fun formatLiveSurfaceRowLabel(deviceName: String?): String? =
        formatLiveSurfaceLabel(deviceName)?.let { "실행 화면 $it" }

    fun safeExternalUri(raw: String?): String? {
        if (raw.isNullOrEmpty()) return null
        if (raw.any { it.isISOControl() || it.isWhitespace() }) return null
        val uri = runCatching { URI(raw) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase(Locale.ROOT) ?: return null
        if (scheme != "http" && scheme != "https") return null
        if (uri.host.isNullOrBlank()) return null
        if (uri.rawUserInfo != null) return null
        return raw
    }

    fun isLoopbackHost(raw: String?): Boolean {
        val safe = safeExternalUri(raw) ?: return false
        val host = runCatching { URI(safe).host }.getOrNull()?.lowercase(Locale.ROOT) ?: return false
        val hasBrackets = host.startsWith('[') && host.endsWith(']')
        if (hasBrackets) {
            val ipv6 = parseIpv6(host.substring(1, host.length - 1)) ?: return false
            return isLoopbackIpv6(ipv6)
        }
        if (host.contains('[') || host.contains(']')) return false
        val normalized = host.removeSuffix(".")
        if (normalized.isEmpty()) return false
        if (normalized == "localhost" || normalized.endsWith(".localhost")) return true
        val ipv4 = parseIpv4(normalized)
        if (ipv4 != null) return isLoopbackIpv4(ipv4)
        val ipv6 = parseIpv6(normalized)
        if (ipv6 != null) return isLoopbackIpv6(ipv6)
        return false
    }

    private fun isHexDigit(ch: Char): Boolean =
        ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F'

    private fun parseIpv4(raw: String): ByteArray? {
        val parts = raw.split('.')
        if (parts.size != 4) return null
        val out = ByteArray(4)
        for (i in 0 until 4) {
            val part = parts[i]
            if (part.isEmpty() || part.length > 3) return null
            if (part.length > 1 && part[0] == '0') return null
            if (part.any { it !in '0'..'9' }) return null
            val value = part.toInt()
            if (value > 255) return null
            out[i] = value.toByte()
        }
        return out
    }

    private fun parseIpv6Groups(part: String, allowIpv4Tail: Boolean): List<Int>? {
        if (part.isEmpty()) return emptyList()
        val tokens = part.split(':')
        val out = ArrayList<Int>(8)
        for ((idx, token) in tokens.withIndex()) {
            if (token.contains('.')) {
                if (!allowIpv4Tail || idx != tokens.lastIndex) return null
                val v4 = parseIpv4(token) ?: return null
                out.add(((v4[0].toInt() and 0xFF) shl 8) or (v4[1].toInt() and 0xFF))
                out.add(((v4[2].toInt() and 0xFF) shl 8) or (v4[3].toInt() and 0xFF))
            } else {
                if (token.isEmpty() || token.length > 4) return null
                if (token.any { !isHexDigit(it) }) return null
                out.add(token.toInt(16))
            }
        }
        return out
    }

    private fun parseIpv6(raw: String): ByteArray? {
        if (!raw.contains(':') || raw.contains('%')) return null
        val doubleColonIdx = raw.indexOf("::")
        val hextets = if (doubleColonIdx == -1) {
            val groups = parseIpv6Groups(raw, allowIpv4Tail = true) ?: return null
            if (groups.size != 8) return null
            groups
        } else {
            if (raw.indexOf("::", doubleColonIdx + 2) != -1) return null
            val left = parseIpv6Groups(raw.substring(0, doubleColonIdx), allowIpv4Tail = false) ?: return null
            val right = parseIpv6Groups(raw.substring(doubleColonIdx + 2), allowIpv4Tail = true) ?: return null
            val missing = 8 - (left.size + right.size)
            if (missing < 1) return null
            buildList(8) {
                addAll(left)
                repeat(missing) { add(0) }
                addAll(right)
            }
        }
        val out = ByteArray(16)
        for (i in 0 until 8) {
            out[i * 2] = ((hextets[i] ushr 8) and 0xFF).toByte()
            out[i * 2 + 1] = (hextets[i] and 0xFF).toByte()
        }
        return out
    }

    private fun isLoopbackIpv4(bytes: ByteArray, offset: Int = 0): Boolean {
        val b0 = bytes[offset].toInt() and 0xFF
        val b1 = bytes[offset + 1].toInt() and 0xFF
        val b2 = bytes[offset + 2].toInt() and 0xFF
        val b3 = bytes[offset + 3].toInt() and 0xFF
        return b0 == 127 || (b0 == 0 && b1 == 0 && b2 == 0 && b3 == 0)
    }

    private fun isLoopbackIpv6(bytes: ByteArray): Boolean {
        val first10Zero = (0 until 10).all { bytes[it] == 0.toByte() }
        if (first10Zero && bytes[10] == 0.toByte() && bytes[11] == 0.toByte() &&
            bytes[12] == 0.toByte() && bytes[13] == 0.toByte() && bytes[14] == 0.toByte()
        ) {
            return bytes[15] == 0.toByte() || bytes[15] == 1.toByte()
        }
        if (first10Zero && bytes[10] == 0xFF.toByte() && bytes[11] == 0xFF.toByte()) {
            return isLoopbackIpv4(bytes, offset = 12)
        }
        return false
    }

    fun formatArtifactSize(sizeBytes: Long): String = when {
        sizeBytes <= 0L -> "0 B"
        sizeBytes < 1024L -> "$sizeBytes B"
        sizeBytes < 1024L * 1024L -> "${sizeBytes / 1024L} KB"
        else -> "${sizeBytes / (1024L * 1024L)} MB"
    }
}
