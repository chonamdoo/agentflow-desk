package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive

@Serializable
enum class MobileScope(
    val wire: String,
    val labelKo: String,
    val canMutate: Boolean,
) {
    MOBILE_STANDARD("mobile:standard", "승인·검토", canMutate = true),
    MOBILE_READONLY("mobile:readonly", "보기만", canMutate = false),
    QA_NODE("qa:node", "QA 노드", canMutate = false),
    DESKTOP_ATTACH("desktop:attach", "데스크톱 연결", canMutate = false);

    companion object {
        fun fromWire(raw: String?): MobileScope? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }

        fun isMobileOwner(raw: String?): Boolean = fromWire(raw) == MOBILE_STANDARD
    }
}

@Serializable
enum class HostMode(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    NORMAL("normal", "정상", StatusTone.DONE),
    BOOT_HOLD("boot-hold", "재개 대기", StatusTone.NEEDS),
    QUARANTINE("quarantine", "격리 · Serve 오프라인", StatusTone.FAILED),
    ADOPTING("adopting", "복원 인수 중", StatusTone.REFUSAL);

    companion object {
        fun fromWire(raw: String?): HostMode {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: NORMAL
        }
    }
}

@Immutable
@Serializable
data class HostStatus(
    val mode: HostMode = HostMode.NORMAL,
    val headlessHost: Boolean = false,
    val canResume: Boolean = false,
    val instanceId: String = "",
) {
    fun canUserResume(scope: String?): Boolean =
        mode == HostMode.BOOT_HOLD && canResume && MobileScope.isMobileOwner(scope)
}

@Immutable
@Serializable
data class HostResumeResult(
    val ok: Boolean,
    val mode: HostMode,
    val restarting: Boolean,
)

@Serializable
enum class QaPlatform(
    val wire: String,
    val label: String,
) {
    ANDROID("android", "Android"),
    IOS("ios", "iOS");

    companion object {
        fun fromWire(raw: String?): QaPlatform? {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized }
        }
    }
}

@Serializable
enum class QaRequestState(
    val wire: String,
    val labelKo: String,
) {
    DRAFT("draft", "승인 대기"),
    APPROVED("approved", "승인됨"),
    CLOSED("closed", "종료됨");

    companion object {
        fun fromWire(raw: String?): QaRequestState {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: DRAFT
        }
    }
}

@Serializable
enum class QaJobState(
    val wire: String,
    val labelKo: String,
) {
    QUEUED("queued", "대기"),
    LEASED("leased", "임대됨"),
    RUNNING("running", "실행 중"),
    REPORTED("reported", "보고됨"),
    UNKNOWN("unknown", "실행 미확인"),
    CANCELLED("cancelled", "취소 완료");

    companion object {
        fun fromWire(raw: String?): QaJobState {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: QUEUED
        }
    }
}

@Serializable
enum class QaAttemptCause(val wire: String) {
    INITIAL("initial"),
    HUMAN_RERUN("human_rerun");

    companion object {
        fun fromWire(raw: String?): QaAttemptCause {
            val normalized = raw?.trim()?.lowercase().orEmpty()
            return entries.firstOrNull { it.wire == normalized } ?: INITIAL
        }
    }
}

@Serializable
enum class QaVerdict(
    val wire: String,
    val labelKo: String,
    val tone: StatusTone,
) {
    PASS("PASS", "통과", StatusTone.DONE),
    FAIL("FAIL", "실패", StatusTone.FAILED),
    BLOCKED("BLOCKED", "판정 못 함", StatusTone.REFUSAL),
    UNKNOWN("unknown", "실행 미확인", StatusTone.NEEDS);

    val isAfRunDone: Boolean
        get() = false

    companion object {
        fun fromWire(raw: String?): QaVerdict = when (raw?.trim()?.uppercase()) {
            "PASS" -> PASS
            "FAIL" -> FAIL
            "BLOCKED", "INCONCLUSIVE", "NOT_RUN", "SKIPPED" -> BLOCKED
            else -> UNKNOWN
        }
    }
}

@Serializable
enum class QaOverallStatus(
    val labelKo: String,
    val tone: StatusTone,
) {
    PASS("통과", StatusTone.DONE),
    FAIL("실패", StatusTone.FAILED),
    BLOCKED("판정 못 함", StatusTone.REFUSAL),
    UNKNOWN("실행 미확인", StatusTone.NEEDS),
    QUEUED("대기", StatusTone.IDLE);

    val isAfRunDone: Boolean
        get() = false
}

@Immutable
@Serializable
data class QaArtifact(
    val artifactId: String,
    val kind: String,
    val relPath: String,
    val sha256: String,
    val bytes: Long,
    val mimeType: String = "image/png",
) {
    val isImage: Boolean
        get() = mimeType.startsWith("image/", ignoreCase = true) ||
            kind.contains("screenshot", ignoreCase = true) ||
            relPath.endsWith(".png", ignoreCase = true) ||
            relPath.endsWith(".jpg", ignoreCase = true) ||
            relPath.endsWith(".jpeg", ignoreCase = true) ||
            relPath.endsWith(".webp", ignoreCase = true)
}

@Immutable
@Serializable
data class QaTestResult(
    val testId: String,
    val name: String,
    val status: QaVerdict,
    val durationMs: Long = 0L,
    val message: String? = null,
)

@Immutable
@Serializable
data class QaJobResult(
    val status: QaVerdict,
    val code: String? = null,
    val builtCommitSha: String = "",
    val artifactSha256: String = "",
    val installedSha256: String = "",
    val appQaRunId: String = "",
    val deviceId: String = "",
    val deviceName: String = "",
    val osVersion: String = "",
    val requiredTestIds: List<String> = emptyList(),
    val tests: List<QaTestResult> = emptyList(),
    val failedStep: String? = null,
    val resultSha256: String = "",
    val isAfRunDone: Boolean = false,
) {
    init {
        require(!isAfRunDone) { "QA verdict never satisfies af run.done" }
    }

    val hashesMatch: Boolean
        get() = artifactSha256.isNotBlank() && artifactSha256.equals(installedSha256, ignoreCase = true)

    val passedRequiredCount: Int
        get() = requiredTestIds.count { reqId ->
            tests.any { it.testId == reqId && it.status == QaVerdict.PASS }
        }
}

@Immutable
@Serializable
data class QaAttempt(
    val requestId: String,
    val platform: QaPlatform,
    val attempt: Int,
    val state: QaJobState,
    val cause: QaAttemptCause = QaAttemptCause.INITIAL,
    val cancelRequestedAt: String? = null,
    val result: QaJobResult? = null,
    val artifacts: List<QaArtifact> = emptyList(),
) {
    val isCancelInFlight: Boolean
        get() = !cancelRequestedAt.isNullOrBlank() &&
            state != QaJobState.CANCELLED &&
            state != QaJobState.REPORTED

    fun cancelStatusLabel(nodeOnline: Boolean): String? = when {
        state == QaJobState.CANCELLED -> "취소 완료"
        isCancelInFlight -> if (nodeOnline) "취소 요청됨" else "취소 요청됨 · 노드 오프라인"
        else -> null
    }

    fun effectiveStatus(): QaOverallStatus = when (state) {
        QaJobState.REPORTED -> when (result?.status) {
            QaVerdict.PASS -> QaOverallStatus.PASS
            QaVerdict.FAIL -> QaOverallStatus.FAIL
            QaVerdict.BLOCKED -> QaOverallStatus.BLOCKED
            QaVerdict.UNKNOWN, null -> QaOverallStatus.UNKNOWN
        }
        QaJobState.UNKNOWN -> QaOverallStatus.UNKNOWN
        QaJobState.CANCELLED -> QaOverallStatus.BLOCKED
        QaJobState.QUEUED, QaJobState.LEASED, QaJobState.RUNNING -> QaOverallStatus.QUEUED
    }
}

@Immutable
@Serializable
data class QaRequest(
    val requestId: String,
    val projectId: String,
    val afRun: String,
    val cardKey: String,
    val afRequestId: String? = null,
    val commitSha: String,
    val suiteId: String,
    val suiteVersion: String,
    val requiredPlatforms: List<QaPlatform>,
    val payloadSha256: String,
    val state: QaRequestState,
    val approvedBy: String? = null,
    val approvedAt: String? = null,
    val attempts: List<QaAttempt> = emptyList(),
    val botProseNote: String = "",
    val isAfRunDone: Boolean = false,
) {
    init {
        require(!isAfRunDone) { "QA request never satisfies af run.done" }
    }

    val overallVerdict: QaOverallStatus
        get() = QaVerdictAggregator.computeOverall(requiredPlatforms, attempts)

    fun latestAttempt(platform: QaPlatform): QaAttempt? =
        attempts.filter { it.platform == platform }.maxByOrNull { it.attempt }

    fun attemptFor(platform: QaPlatform, attemptNumber: Int): QaAttempt? =
        attempts.firstOrNull { it.platform == platform && it.attempt == attemptNumber }

    fun attemptNumbers(): List<Int> =
        attempts.map { it.attempt }.distinct().sorted()

    fun artifactsFor(platform: QaPlatform, attemptNumber: Int): List<QaArtifact> =
        attemptFor(platform, attemptNumber)?.artifacts.orEmpty()
}

object QaVerdictAggregator {
    fun computeOverall(
        requiredPlatforms: List<QaPlatform>,
        attempts: List<QaAttempt>,
    ): QaOverallStatus {
        if (requiredPlatforms.isEmpty()) return QaOverallStatus.BLOCKED
        val statuses = requiredPlatforms.distinct().map { platform ->
            val latest = attempts
                .filter { it.platform == platform }
                .maxByOrNull { it.attempt }
            latest?.effectiveStatus() ?: QaOverallStatus.QUEUED
        }
        if (statuses.all { it == QaOverallStatus.PASS }) return QaOverallStatus.PASS
        if (statuses.any { it == QaOverallStatus.FAIL }) return QaOverallStatus.FAIL
        if (statuses.any { it == QaOverallStatus.BLOCKED }) return QaOverallStatus.BLOCKED
        if (statuses.any { it == QaOverallStatus.UNKNOWN }) return QaOverallStatus.UNKNOWN
        return QaOverallStatus.QUEUED
    }
}

object QaActionPolicy {
    fun canApprove(scope: String?, request: QaRequest): Boolean =
        MobileScope.isMobileOwner(scope) && request.state == QaRequestState.DRAFT

    fun canCancel(scope: String?, attempt: QaAttempt): Boolean =
        MobileScope.isMobileOwner(scope) &&
            !attempt.isCancelInFlight &&
            attempt.state in setOf(
                QaJobState.QUEUED,
                QaJobState.LEASED,
                QaJobState.RUNNING,
                QaJobState.UNKNOWN,
            )

    fun canRerun(scope: String?, request: QaRequest): Boolean =
        MobileScope.isMobileOwner(scope) && request.state == QaRequestState.APPROVED

    fun canResumeHost(scope: String?, hostStatus: HostStatus?): Boolean =
        hostStatus != null && hostStatus.canUserResume(scope)
}

object BotControlPolicy {
    fun canToggleBotState(
        scope: String?,
        estopActive: Boolean,
        hostMode: HostMode,
        currentlyPaused: Boolean,
    ): Boolean {
        if (!MobileScope.isMobileOwner(scope) || estopActive) return false
        if (hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING) return false
        if (currentlyPaused && hostMode == HostMode.BOOT_HOLD) return false
        return true
    }

    fun canToggleRoutine(
        scope: String?,
        estopActive: Boolean,
        hostMode: HostMode,
        currentlyPaused: Boolean,
    ): Boolean {
        if (!MobileScope.isMobileOwner(scope) || estopActive) return false
        if (hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING) return false
        if (currentlyPaused && hostMode == HostMode.BOOT_HOLD) return false
        return true
    }

    fun canResolveWorkflowHandoff(
        scope: String?,
        estopActive: Boolean,
        hostMode: HostMode,
    ): Boolean =
        MobileScope.isMobileOwner(scope) &&
            !estopActive &&
            hostMode != HostMode.QUARANTINE &&
            hostMode != HostMode.ADOPTING

    fun canApproveOutboundSend(
        scope: String?,
        estopActive: Boolean,
        hostMode: HostMode,
    ): Boolean =
        MobileScope.isMobileOwner(scope) &&
            !estopActive &&
            hostMode == HostMode.NORMAL

    fun canResolveBrowserWall(
        scope: String?,
        estopActive: Boolean,
        hostMode: HostMode,
    ): Boolean =
        MobileScope.isMobileOwner(scope) &&
            !estopActive &&
            hostMode != HostMode.QUARANTINE &&
            hostMode != HostMode.ADOPTING
}

@Immutable
data class QaRealDeviceCheckRow(
    val labelKo: String,
    val descriptionKo: String,
    val requiredChecksKo: List<String>,
    val automatedPass: Boolean,
    val automatedVerdict: QaVerdict?,
)

object QaManualCheckPolicy {
    const val LABEL_KO = "실기기 확인 필요 (자동 판정 없음)"
    private val CHECKS = listOf("생체 인증", "PIN", "실제 푸시 수신")

    fun evaluate(request: QaRequest): QaRealDeviceCheckRow {
        require(!request.isAfRunDone) { "QA request never satisfies af run.done" }
        return QaRealDeviceCheckRow(
            labelKo = LABEL_KO,
            descriptionKo = "생체 인증·PIN·실제 푸시 수신은 AVD/Simulator 결과로 자동 통과되지 않으며 보유 실기기에서 직접 확인합니다.",
            requiredChecksKo = CHECKS,
            automatedPass = false,
            automatedVerdict = null,
        )
    }
}

@Immutable
@Serializable
data class QaResumeAnchor(
    val afRun: String,
    val requestId: String,
    val attempt: Int? = null,
    val platform: QaPlatform? = null,
)

@Immutable
@Serializable
data class QaPushPayload(
    val kind: String,
    val afRun: String,
    val requestId: String,
    val platform: QaPlatform,
    val status: QaVerdict,
    val attempt: Int? = null,
    val failedStep: String? = null,
    val evidencePath: String? = null,
) {
    val shouldNotify: Boolean
        get() = status == QaVerdict.FAIL || status == QaVerdict.BLOCKED || status == QaVerdict.UNKNOWN

    fun toResumeAnchor(): QaResumeAnchor = QaResumeAnchor(
        afRun = afRun,
        requestId = requestId,
        attempt = attempt,
        platform = platform,
    )
}

object QaPushPayloadParser {
    private val json = Json { ignoreUnknownKeys = true }

    fun parse(rawJson: String): QaPushPayload? {
        val root = runCatching { json.decodeFromString(JsonObject.serializer(), rawJson.trim()) }.getOrNull()
            ?: return null
        val obj = (root["data"] as? JsonObject) ?: root
        val kind = obj["kind"]?.jsonPrimitive?.contentOrNull?.trim().orEmpty()
        if (kind != "qa.result") return null
        val afRun = obj["afRun"]?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val requestId = obj["requestId"]?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val platform = QaPlatform.fromWire(obj["platform"]?.jsonPrimitive?.contentOrNull) ?: return null
        val status = QaVerdict.fromWire(obj["status"]?.jsonPrimitive?.contentOrNull)
        val evidencePath = obj["evidencePath"]?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
        val cardId = obj["cardId"]?.jsonPrimitive?.contentOrNull?.trim()
            ?: root["cardId"]?.jsonPrimitive?.contentOrNull?.trim()
        val attempt = obj["attempt"]?.jsonPrimitive?.intOrNull
            ?: parseAttemptFromEvidencePath(evidencePath)
            ?: parseAttemptFromCardId(cardId)
        return QaPushPayload(
            kind = kind,
            afRun = afRun,
            requestId = requestId,
            platform = platform,
            status = status,
            attempt = attempt,
            failedStep = obj["failedStep"]?.jsonPrimitive?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() },
            evidencePath = evidencePath,
        )
    }

    fun parseFromMap(data: Map<String, String>): QaPushPayload? {
        if (data["kind"]?.trim() != "qa.result") return null
        val afRun = data["afRun"]?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val requestId = data["requestId"]?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val platform = QaPlatform.fromWire(data["platform"]) ?: return null
        val status = QaVerdict.fromWire(data["status"])
        val evidencePath = data["evidencePath"]?.trim()?.takeIf { it.isNotEmpty() }
        val attempt = data["attempt"]?.trim()?.toIntOrNull()
            ?: parseAttemptFromEvidencePath(evidencePath)
            ?: parseAttemptFromCardId(data["cardId"]?.trim())
        return QaPushPayload(
            kind = "qa.result",
            afRun = afRun,
            requestId = requestId,
            platform = platform,
            status = status,
            attempt = attempt,
            failedStep = data["failedStep"]?.trim()?.takeIf { it.isNotEmpty() },
            evidencePath = evidencePath,
        )
    }

    private fun parseAttemptFromEvidencePath(path: String?): Int? {
        if (path.isNullOrBlank()) return null
        val queryMatch = Regex("[?&]attempt=(\\d+)(?:&|$)").find(path)
        if (queryMatch != null) return queryMatch.groupValues[1].toIntOrNull()
        val pathMatch = Regex("/jobs/(?:android|ios)/(\\d+)(?:/|$)").find(path) ?: return null
        return pathMatch.groupValues[1].toIntOrNull()
    }

    private fun parseAttemptFromCardId(cardId: String?): Int? {
        if (cardId.isNullOrBlank()) return null
        val match = Regex("^qa:[^:]+:(?:android|ios):(\\d+)$").find(cardId) ?: return null
        return match.groupValues[1].toIntOrNull()
    }
}

object QaDeepLinkParser {
    fun toUriString(anchor: QaResumeAnchor): String {
        val params = buildList {
            add("afRun=${encode(anchor.afRun)}")
            add("requestId=${encode(anchor.requestId)}")
            anchor.attempt?.let { add("attempt=$it") }
            anchor.platform?.let { add("platform=${encode(it.wire)}") }
        }
        return "agentflow://qa?${params.joinToString("&")}"
    }

    fun parse(rawUri: String): QaResumeAnchor? {
        val uri = runCatching { URI(rawUri.trim()) }.getOrNull() ?: return null
        if (!uri.scheme.equals("agentflow", ignoreCase = true)) return null
        if (!uri.host.equals("qa", ignoreCase = true)) return null
        val params = parseQuery(uri.rawQuery.orEmpty())
        val afRun = params["afRun"]?.takeIf { it.isNotBlank() } ?: return null
        val requestId = params["requestId"]?.takeIf { it.isNotBlank() } ?: return null
        val attempt = params["attempt"]?.toIntOrNull()
        val platform = QaPlatform.fromWire(params["platform"])
        return QaResumeAnchor(afRun = afRun, requestId = requestId, attempt = attempt, platform = platform)
    }

    private fun encode(value: String): String = URLEncoder.encode(value, StandardCharsets.UTF_8.name())

    private fun parseQuery(rawQuery: String): Map<String, String> {
        if (rawQuery.isBlank()) return emptyMap()
        val result = LinkedHashMap<String, String>()
        for (pair in rawQuery.split('&')) {
            if (pair.isBlank()) continue
            val idx = pair.indexOf('=')
            val key = if (idx >= 0) pair.substring(0, idx) else pair
            val value = if (idx >= 0) pair.substring(idx + 1) else ""
            val decodedKey = URLDecoder.decode(key, StandardCharsets.UTF_8.name())
            val decodedValue = URLDecoder.decode(value, StandardCharsets.UTF_8.name())
            if (decodedKey.isNotEmpty()) result[decodedKey] = decodedValue
        }
        return result
    }
}

@Immutable
data class RemoteAbortHandoffCopy(
    val title: String,
    val body: String,
    val retryGuidance: String,
)

object RemoteAbortCopy {
    fun forExitCode(code: Int): RemoteAbortHandoffCopy = when (AfExitCode.fromCode(code)) {
        AfExitCode.REMOTE_UNREACHABLE -> RemoteAbortHandoffCopy(
            title = "접수 여부 미확인 (종료 코드 75)",
            body = "원격 호스트 응답이 끊겼습니다. 아직 접수되지 않았다고 단정하지 않으며, 호스트가 표지를 저장했을 수 있습니다.",
            retryGuidance = "연결이 돌아오면 보드 상태를 다시 읽고, 표지가 보이지 않으면 같은 대상으로 다시 요청하세요.",
        )
        AfExitCode.ACCEPTED_CLEANUP_PENDING -> RemoteAbortHandoffCopy(
            title = "중단 접수 · 정리 대기 (종료 코드 4)",
            body = "호스트가 중단 요청을 받았고 정리 작업이 이어지고 있습니다.",
            retryGuidance = "다음 스냅샷에서 취소 완료로 바뀌는지 확인하세요.",
        )
        AfExitCode.REFUSED, AfExitCode.BUSY -> RemoteAbortHandoffCopy(
            title = "이번 요청 거절됨 (종료 코드 $code)",
            body = "요청은 실행되지 않았습니다. 다른 화면의 취소 여부는 카드 상태에서 확인하세요.",
            retryGuidance = "잠시 뒤 보드 상태를 확인하고 필요하면 다시 시도하세요.",
        )
        else -> RemoteAbortHandoffCopy(
            title = "중단 상태 확인 필요 (종료 코드 $code)",
            body = "데스크톱이나 터미널에서 실제 접수 여부를 확인하세요.",
            retryGuidance = "보드를 새로 고침해 최신 상태를 확인하세요.",
        )
    }
}
