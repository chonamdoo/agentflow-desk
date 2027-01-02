package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.domain.repository.RecentProjectMaterial
import android.content.Context
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput
import com.agentflow.mobile.core.model.DateTimeValidationResult
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HomeProjectCandidate
import com.agentflow.mobile.core.model.HomeProjectRequestInput
import com.agentflow.mobile.core.model.HomeProjectRequestResult
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionDetailFetchException
import com.agentflow.mobile.core.model.ResumableSession
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ResumeRecoveryResult
import com.agentflow.mobile.core.model.DiffRiskBriefing
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.WorktreeConflictNotice
import com.agentflow.mobile.core.model.RunDoneFacts
import com.agentflow.mobile.core.model.StrictDateTimeValidator
import com.agentflow.mobile.core.model.SubagentStopErrorKind
import com.agentflow.mobile.core.model.SubagentStopException
import com.agentflow.mobile.core.model.SubagentStopOutcomeStatus
import com.agentflow.mobile.core.model.SubagentStopResult
import com.agentflow.mobile.core.model.formatSubagentStopErrorKo
import com.agentflow.mobile.core.model.UnifiedPatchParser
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.CompletionCheckUsageFailure
import com.agentflow.mobile.core.model.ComposerUsage
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.ConfirmHomeProjectRequestDto
import com.agentflow.mobile.core.network.api.WorktreeConflictApi
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.HomeProjectRequestDto
import com.agentflow.mobile.core.network.dto.HomeProjectRequestResponseDto
import com.agentflow.mobile.core.network.dto.SendMessageInputDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.SessionUsageDto
import com.agentflow.mobile.core.network.dto.StopSubagentRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.data.mapper.CompletionCheckMapper
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.domain.repository.HomeInstructionReceipt
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.NotificationReadStore
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SentMessage
import com.agentflow.mobile.domain.repository.QuickInstructionRepository
import com.agentflow.mobile.domain.repository.RecentSessionLogin
import com.agentflow.mobile.domain.repository.SessionRecoveryRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.UsageRepository
import dagger.hilt.android.qualifiers.ApplicationContext
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.concurrent.ConcurrentHashMap
import retrofit2.Response
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

internal fun HostConnectionRepository.requireHost() {
    if (activeProfile.value == null) throw HostNotConnectedException()
}

@Singleton
class EvidenceRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : EvidenceRepository {

    override suspend fun loadEvidence(target: EvidenceTarget): Result<EvidenceDetail> = runSuspendCatching {
        hostRepository.requireHost()
        coroutineScope {
            val diffDeferred = target.sessionId?.let { sessionId ->
                async { api.getSessionDiff(sessionId, DiffRequestDto("session")) }
            }
            val progressDeferred = async { runSuspendCatching { api.getHarnessProgress(target.runId) }.getOrNull()?.body() }
            val visualDeferred = async { runSuspendCatching { api.getQaEvidence(target.runId) }.getOrNull()?.body() }
            var files: List<RunDiffFile> = emptyList()
            var unavailable: String? = null
            var riskBriefing: DiffRiskBriefing? = null
            if (diffDeferred == null) {
                unavailable = "이 작업에 연결된 변경 기록이 없어 Diff를 읽을 수 없습니다."
            } else {
                val response = diffDeferred.await()
                val body = response.body()
                if (response.isSuccessful && body != null) {
                    files = body.files.map { UnifiedPatchParser.parse(it.path, it.patch, it.additions, it.deletions) }
                    riskBriefing = DiffRiskBriefing.parse(body.riskBriefing)
                } else if (
                    response.code() == 409 &&
                    parseApiError(response.errorBody()?.string())?.code == "session_file_evidence_unavailable"
                ) {
                    files = emptyList()
                    unavailable = null
                } else {
                    unavailable = "Diff를 불러오지 못했습니다 (HTTP ${response.code()})."
                }
            }
            val runDone = progressDeferred.await()?.let {
                RunDoneFacts(
                    afRunId = it.managedRun.runId.ifBlank { target.runId },
                    verified = it.managedRun.runDoneVerified,
                    headCommitSha = target.headSha,
                    cardState = it.managedRun.cardState,
                )
            }
            val visual = visualDeferred.await()?.records.orEmpty()
                .flatMap { record ->
                    record.artifacts
                        .filter { it.mimeType.startsWith("image/") }
                        .map { VisualEvidence(record.evidenceId, it.artifactId, it.kind, it.sha256, it.capturedAt) }
                }
            EvidenceDetail(target, files, unavailable, visual, runDone, riskBriefing)
        }
    }
}

@Singleton
class UsageRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val registry: ActiveHostRegistry,
) : UsageRepository {
    private val limits = SubscriptionReader(hostRepository, api, registry)

    private data class DirectoryCacheKey(
        val hostId: String,
        val baseUrl: String,
        val pairedAt: Long,
        val scope: String,
        val target: ComposerDirectoryTarget,
        val skills: Boolean,
        val provider: String?,
    )

    private val directoryCache = ConcurrentHashMap<DirectoryCacheKey, List<ComposerDirectoryItem>>()

    init {
        registry.addInvalidationListener {
            directoryCache.clear()
        }
    }

    private fun matchesActiveHost(
        host: HostProfile,
        endpoint: com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint,
    ): Boolean {
        val active = hostRepository.activeProfile.value ?: return false
        return active.id == host.id &&
            active.baseUrl == host.baseUrl &&
            active.pairedAtEpochMs == host.pairedAtEpochMs &&
            active.scope == host.scope &&
            endpoint.hostId == host.id &&
            endpoint.pairedAtEpochMs == host.pairedAtEpochMs &&
            endpoint.baseUrl == host.baseUrl &&
            registry.snapshot() === endpoint
    }

    override fun cachedComposerDirectoryItems(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
        provider: String?,
        providerDirectory: ProviderDirectory,
    ): List<ComposerDirectoryItem>? {
        val endpoint = registry.snapshot() ?: return null
        if (endpoint.isRevoked ||
            !matchesActiveHost(host, endpoint) ||
            !MobileScope.isMobileOwner(host.scope) ||
            !target.isValid
        ) {
            return null
        }
        val normalizedProvider = if (skills && target !is ComposerDirectoryTarget.Bot) {
            ComposerCommandCompat.resolveCanonicalProvider(provider, providerDirectory)
        } else {
            null
        }
        val key = DirectoryCacheKey(
            hostId = host.id,
            baseUrl = host.baseUrl,
            pairedAt = host.pairedAtEpochMs,
            scope = host.scope,
            target = target,
            skills = skills,
            provider = normalizedProvider,
        )
        return directoryCache[key]
    }

    override fun subscriptionLimits(host: HostProfile) = limits.observe(host)

    override suspend fun completionCheckUsage(host: HostProfile, id: String): Result<CompletionCheckUsage?> =
        runSuspendCatching {
            val response = readSessionUsage(host, id)
            val body = response.takeIf { it.isSuccessful }?.body()?.takeIf { it.sessionId == id }
                ?: throw CompletionCheckUsageFailure(
                    CompletionCheckMapper.usageRefusalReason(response.errorBody()?.string()),
                )
            CompletionCheckMapper.usage(body.completionChecks)
        }

    private suspend fun readSessionUsage(host: HostProfile, id: String): Response<SessionUsageDto> {
        val endpoint = registry.snapshot() ?: throw HostNotConnectedException()
        fun matchesActiveHost(): Boolean {
            val active = hostRepository.activeProfile.value ?: return false
            return active.id == host.id && active.baseUrl == host.baseUrl && active.pairedAtEpochMs == host.pairedAtEpochMs &&
                registry.snapshot() === endpoint
        }
        check(matchesActiveHost() && endpoint.hostId == host.id &&
            endpoint.pairedAtEpochMs == host.pairedAtEpochMs && endpoint.baseUrl == host.baseUrl
        ) { "연결된 서버가 바뀌었어요." }
        if (endpoint.isRevoked) throw UnauthorizedSessionException()
        val response = api.getSessionUsage(id, endpoint.binding)
        check(matchesActiveHost()) { "연결된 서버가 바뀌었어요." }
        if (response.code() == 401 || endpoint.isRevoked) throw UnauthorizedSessionException()
        return response
    }

    override suspend fun sessionUsage(host: HostProfile, id: String): Result<ComposerUsage> = runSuspendCatching {
        val response = readSessionUsage(host, id)
        val summary = response.takeIf { it.isSuccessful }?.body()?.takeIf { it.sessionId == id }?.contextUsage
        check(summary != null) { "컨텍스트를 불러올 수 없습니다." }
        val valid = when (summary.usageStatus) {
            "observed" -> (summary.usedTokens ?: -1L) >= 0 && (summary.remainingTokens ?: 0L) >= 0 &&
                summary.usedPercent?.let { it.isFinite() && it >= 0.0 } != false
            "unknown" -> summary.usedTokens == null && summary.remainingTokens == null && summary.usedPercent == null
            else -> false
        }
        check(valid && (summary.contextWindowTokens ?: 0L) >= 0) { "컨텍스트 사용량을 확인할 수 없어요." }
        ComposerUsage(
            used = summary.usedTokens,
            remaining = summary.remainingTokens,
            capacity = summary.contextWindowTokens,
            percent = summary.usedPercent,
            model = summary.model?.takeIf(String::isNotBlank),
            compactionOwner = summary.compaction?.owner?.takeIf(String::isNotBlank),
            compaction = summary.compaction?.let { c ->
                com.agentflow.mobile.core.model.SessionCompactionInfo(
                    owner = c.owner?.takeIf(String::isNotBlank),
                    source = c.source?.takeIf(String::isNotBlank),
                    inheritedFrom = c.inheritedFrom?.takeIf(String::isNotBlank),
                    thresholdPercent = c.thresholdPercent,
                    thresholdTokens = c.thresholdTokens,
                    wouldTrigger = c.wouldTrigger,
                    recentMessagesWindow = c.recentMessagesWindow,
                    scope = c.scope?.takeIf(String::isNotBlank),
                    conversationId = c.conversationId?.takeIf(String::isNotBlank),
                    autoCompactCount = c.autoCompactCount,
                    manualCompactCount = c.manualCompactCount,
                    totalCompactCount = c.totalCompactCount,
                    deskCompactCount = c.deskCompactCount,
                    providerCompactCount = c.providerCompactCount,
                    countStatus = c.countStatus?.takeIf(String::isNotBlank),
                    idle = c.idle?.let { idle ->
                        com.agentflow.mobile.core.model.SessionIdleCompactionInfo(
                            owner = idle.owner?.takeIf(String::isNotBlank),
                            source = idle.source?.takeIf(String::isNotBlank),
                            minUsedPercent = idle.minUsedPercent,
                            minUsedTokens = idle.minUsedTokens,
                            cacheLifetimeMs = idle.cacheLifetimeMs,
                            wouldTrigger = idle.wouldTrigger,
                            blockedReason = idle.blockedReason?.takeIf(String::isNotBlank),
                            idleCompactCount = idle.idleCompactCount,
                        )
                    },
                )
            },
        )
    }

    override suspend fun composerDirectoryItems(
        host: HostProfile,
        target: ComposerDirectoryTarget,
        skills: Boolean,
        provider: String?,
        providerDirectory: ProviderDirectory,
    ): Result<List<ComposerDirectoryItem>> = runSuspendCatching {
        val endpoint = registry.snapshot() ?: throw HostNotConnectedException()
        check(matchesActiveHost(host, endpoint)) { "연결된 서버가 바뀌었어요." }
        if (endpoint.isRevoked) {
            directoryCache.clear()
            throw UnauthorizedSessionException()
        }
        check(MobileScope.isMobileOwner(host.scope)) { "읽기 전용 기기에서는 후보를 불러올 수 없어요." }

        val targetId = when (target) {
            ComposerDirectoryTarget.Home -> null
            is ComposerDirectoryTarget.Project -> requireComposerTargetId(target.projectId)
            is ComposerDirectoryTarget.Session -> requireComposerTargetId(target.sessionId)
            is ComposerDirectoryTarget.Bot -> requireComposerTargetId(target.botId)
        }
        val rawProvider = provider?.trim().orEmpty()
        val normalizedProvider = if (skills && target !is ComposerDirectoryTarget.Bot && rawProvider.isNotEmpty()) {
            requireNotNull(ComposerCommandCompat.resolveCanonicalProvider(rawProvider, providerDirectory)) {
                "프로바이더를 확인할 수 없어요."
            }
        } else {
            null
        }
        val cacheKey = DirectoryCacheKey(
            hostId = host.id,
            baseUrl = host.baseUrl,
            pairedAt = host.pairedAtEpochMs,
            scope = host.scope,
            target = target,
            skills = skills,
            provider = normalizedProvider,
        )

        if (!skills) {
            if (!target.hasFiles) return@runSuspendCatching emptyList()
            val response = when (target) {
                is ComposerDirectoryTarget.Project -> api.getProjectFiles(requireNotNull(targetId), endpoint.binding)
                is ComposerDirectoryTarget.Session -> api.getSessionFiles(requireNotNull(targetId), endpoint.binding)
                ComposerDirectoryTarget.Home,
                is ComposerDirectoryTarget.Bot,
                -> return@runSuspendCatching emptyList()
            }
            check(matchesActiveHost(host, endpoint)) { "연결된 서버가 바뀌었어요." }
            if (response.code() == 401 || endpoint.isRevoked) {
                directoryCache.clear()
                throw UnauthorizedSessionException()
            }
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                directoryCache.remove(cacheKey)
                throw IllegalStateException("파일 목록을 불러올 수 없습니다.")
            }
            return@runSuspendCatching body.entries
                .asSequence()
                .filter { it.kind == ComposerDirectoryItem.KIND_FILE }
                .mapNotNull { normalizeComposerDirectoryEntry(it.path, skills = false) }
                .distinct()
                .map { path -> ComposerDirectoryItem(name = path, kind = ComposerDirectoryItem.KIND_FILE) }
                .toList()
                .also { items ->
                    if (matchesActiveHost(host, endpoint) && !endpoint.isRevoked) {
                        directoryCache[cacheKey] = items
                    }
                }
        }

        if (target is ComposerDirectoryTarget.Bot) {
            val id = requireNotNull(targetId)
            val response = api.getBotSkills(id, endpoint.binding)
            check(matchesActiveHost(host, endpoint)) { "연결된 서버가 바뀌었어요." }
            if (response.code() == 401 || endpoint.isRevoked) {
                directoryCache.clear()
                throw UnauthorizedSessionException()
            }
            val body = response.body()?.takeIf { it.botId == id }
            if (!response.isSuccessful || body == null) {
                directoryCache.remove(cacheKey)
                throw IllegalStateException("스킬 목록을 불러올 수 없습니다.")
            }
            return@runSuspendCatching body.skills
                .asSequence()
                .map { pin -> pin.skillId.takeIf(String::isNotBlank) ?: pin.name.orEmpty() }
                .mapNotNull { normalizeComposerDirectoryEntry(it, skills = true, isSkillKind = true) }
                .distinct()
                .map { name -> ComposerDirectoryItem(name = name, kind = ComposerDirectoryItem.KIND_SKILL) }
                .toList()
                .also { items ->
                    if (matchesActiveHost(host, endpoint) && !endpoint.isRevoked) {
                        directoryCache[cacheKey] = items
                    }
                }
        }

        val response = when (target) {
            ComposerDirectoryTarget.Home -> api.getCommands(normalizedProvider, endpoint.binding)
            is ComposerDirectoryTarget.Project -> api.getProjectCommands(requireNotNull(targetId), normalizedProvider, endpoint.binding)
            is ComposerDirectoryTarget.Session -> api.getSessionCommands(requireNotNull(targetId), normalizedProvider, endpoint.binding)
            is ComposerDirectoryTarget.Bot -> error("unreachable")
        }
        check(matchesActiveHost(host, endpoint)) { "연결된 서버가 바뀌었어요." }
        if (response.code() == 401 || endpoint.isRevoked) {
            directoryCache.clear()
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            directoryCache.remove(cacheKey)
            throw IllegalStateException("스킬 목록을 불러올 수 없습니다.")
        }
        val normalized = body.asSequence()
            .mapNotNull { entry ->
                val kind = entry.kind.trim().lowercase().ifEmpty { ComposerDirectoryItem.KIND_COMMAND }
                if (kind == ComposerDirectoryItem.KIND_FILE) return@mapNotNull null
                val isSkillKind = kind == ComposerDirectoryItem.KIND_SKILL
                val name = normalizeComposerDirectoryEntry(entry.name, skills = true, isSkillKind = isSkillKind)
                    ?: return@mapNotNull null
                ComposerDirectoryItem(
                    name = name,
                    kind = kind,
                    description = entry.description.trim(),
                    provider = ComposerCommandCompat.resolveCanonicalProvider(entry.provider, providerDirectory),
                    argumentHint = entry.argumentHint?.trim()?.takeIf(String::isNotEmpty),
                )
            }
            .distinctBy { it.stableKey }
            .toList()
        ComposerCommandCompat.filterForProvider(normalized, normalizedProvider, providerDirectory)
            .also { items ->
                if (matchesActiveHost(host, endpoint) && !endpoint.isRevoked) {
                    directoryCache[cacheKey] = items
                }
            }
    }

    private fun requireComposerTargetId(id: String): String {
        require(ComposerDirectoryTarget.isValidTargetId(id)) { "대상을 확인할 수 없어요." }
        return id
    }

    private fun normalizeComposerDirectoryEntry(
        raw: String,
        skills: Boolean,
        isSkillKind: Boolean = skills,
    ): String? {
        val cleaned = if (skills && isSkillKind) {
            raw.removePrefix("skill:")
        } else {
            if (skills && raw.startsWith("skill:")) return null
            raw
        }
        if (cleaned.isEmpty() || cleaned.startsWith("/") || cleaned.startsWith("\\")) return null
        if (cleaned.any { ch ->
                ch.isISOControl() ||
                    Character.getType(ch) == Character.FORMAT.toInt() ||
                    ch == '@' ||
                    ch == '"' ||
                    ch == '\\'
            }
        ) {
            return null
        }
        if (skills) {
            val valid = if (isSkillKind) {
                ComposerDirectoryTarget.isSafeSkillSlug(cleaned)
            } else {
                ComposerDirectoryTarget.isSafeSlashCommandName(cleaned)
            }
            if (!valid) return null
        } else {
            if (cleaned.isBlank()) return null
            if (cleaned.length >= 2 && cleaned[0].isLetter() && cleaned[1] == ':') return null
            if (cleaned.split('/').any { it.isEmpty() || it == "." || it == ".." }) return null
        }
        return cleaned
    }

    override suspend fun load(): Result<UsageSnapshot> = runSuspendCatching {
        hostRepository.requireHost()
        val zone = ZoneId.systemDefault()
        val to = LocalDate.now(zone)
        val firstOfPrevMonth = to.minusMonths(1).withDayOfMonth(1)
        val sixtyOneDaysAgo = to.minusDays(61)
        val from = if (firstOfPrevMonth.isBefore(sixtyOneDaysAgo)) firstOfPrevMonth else sixtyOneDaysAgo
        val tzOffsetMinutes = (zone.rules.getOffset(Instant.now()).totalSeconds / 60).coerceIn(-840, 840)
        val fromIso = from.toString()
        val toIso = to.toString()
        val rangeValidation = StrictDateTimeValidator.validateDateRange(fromIso, toIso)
        if (rangeValidation is DateTimeValidationResult.Invalid) {
            throw IllegalArgumentException(rangeValidation.reasonKo)
        }
        coroutineScope {
            val reportDeferred = async { api.getUsageReport(fromIso, toIso, tzOffsetMinutes) }
            val limitsDeferred = async { runSuspendCatching { api.getUsageLimits() } }
            val budgetsDeferred = async { runSuspendCatching { api.getUsageBudgets() }.getOrNull()?.body() }
            val report = reportDeferred.await()
            if (report.code() == 401) throw UnauthorizedSessionException()
            val body = report.body()
            if (!report.isSuccessful || body == null) {
                val err = parseApiError(report.errorBody()?.string())
                val invalidDate = mapInvalidDateTimeError(err?.code)
                throw IllegalStateException(invalidDate ?: "사용량 조회 실패 (HTTP ${report.code()})")
            }
            val limitsResult = limitsDeferred.await()
            val limitsResponse = limitsResult.getOrNull()
            val limitsFailed = limitsResult.isFailure || limitsResponse == null || !limitsResponse.isSuccessful
            val limitsBody = limitsResponse?.takeIf { it.isSuccessful }?.body()
            DeskMappers.mapUsage(body, limitsBody, budgetsDeferred.await(), limitsFailed = limitsFailed)
        }
    }
}

@Singleton
class IncidentRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : IncidentRepository {

    override suspend fun load(): Result<IncidentOverview> = runSuspendCatching {
        hostRepository.requireHost()
        val response = api.getIncidents()
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 403) throw SecurityException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException("장애 초안 조회 실패 (HTTP ${response.code()})")
        }
        DeskMappers.mapIncidents(body)
    }
}

private val explicitLoginExpiry = Regex(
    """(?:^|: )(?:(?:(?:your |oauth |access )?(?:session|token|login) (?:has |is )?expired|expired token)(?=$|[.,!:]| and )""" +
        """|(?:로그인 |액세스 )?(?:세션|토큰|인증|로그인)[이가]? 만료 ?(?:됐습니다|되었습니다|됐어요|되었어요|됨|되어 |돼 |$))""",
    RegexOption.IGNORE_CASE,
)

@Singleton
class QuickInstructionRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val registry: ActiveHostRegistry,
    private val sessionCache: SessionDetailCache = SessionDetailCache(registry),
) : QuickInstructionRepository {

    override suspend fun recentProjectMaterial(host: HostProfile, projectId: String): Result<RecentProjectMaterial?> = runSuspendCatching {
        val endpoint = registry.snapshot() ?: return@runSuspendCatching null
        if (hostRepository.activeProfile.value != host || endpoint.isRevoked ||
            endpoint.hostId != host.id || endpoint.pairedAtEpochMs != host.pairedAtEpochMs || endpoint.baseUrl != host.baseUrl
        ) return@runSuspendCatching null
        val response = api.getRecentProjectMaterialKind(projectId, endpoint.binding)
        if (registry.snapshot() !== endpoint || endpoint.isRevoked ||
            hostRepository.activeProfile.value != host
        ) return@runSuspendCatching null
        if (!response.isSuccessful) {
            if (response.code() in 500..599) {
                throw IllegalStateException("최근 자료를 불러오지 못했습니다 (HTTP ${response.code()})")
            }
            return@runSuspendCatching null
        }
        response.body()?.takeIf { it.projectId == projectId }?.items?.firstOrNull()
            ?.takeIf { it.projectId == projectId }
            ?.let { RecentProjectMaterial(it.kind, it.title, it.excerpt) }
    }

    override suspend fun recentSessionLogin(
        host: HostProfile,
        session: ProjectSessionSummary,
    ): Result<RecentSessionLogin?> = runSuspendCatching {
        val endpoint = registry.snapshot() ?: return@runSuspendCatching null
        if (hostRepository.activeProfile.value != host || endpoint.isRevoked ||
            endpoint.hostId != host.id || endpoint.pairedAtEpochMs != host.pairedAtEpochMs || endpoint.baseUrl != host.baseUrl
        ) return@runSuspendCatching null
        val response = api.getRecentSessionTurn(session.sessionId, endpoint.binding)
        if (registry.snapshot() !== endpoint || endpoint.isRevoked ||
            hostRepository.activeProfile.value != host || !response.isSuccessful
        ) return@runSuspendCatching null
        val detail = response.body() ?: return@runSuspendCatching null
        val current = detail.session?.let { DeskMappers.mapProjectSession(it) } ?: return@runSuspendCatching null
        if (current.sessionId != session.sessionId || current.projectId != session.projectId ||
            current.isActiveTurn || current.isArchived || current.statusTone == StatusTone.DONE ||
            current.updatedAtEpochMs < session.updatedAtEpochMs
        ) return@runSuspendCatching null
        val last = detail.items.maxByOrNull { it.position } ?: return@runSuspendCatching null
        if (last.sessionId.isNotEmpty() && last.sessionId != session.sessionId) return@runSuspendCatching null
        val item = last.item as? JsonObject ?: return@runSuspendCatching null
        if ((item["kind"] as? JsonPrimitive)?.content != "error") return@runSuspendCatching null
        val error = item["error"] as? JsonObject ?: return@runSuspendCatching null
        val code = (error["code"] as? JsonPrimitive)?.content
        val message = (error["message"] as? JsonPrimitive)?.content.orEmpty()
        if (code != "auth_required") return@runSuspendCatching null
        if (explicitLoginExpiry.containsMatchIn(message.lineSequence().first())) {
            RecentSessionLogin.EXPIRED
        } else {
            RecentSessionLogin.REQUIRED
        }
    }

    override suspend fun resolveSession(): Result<ProjectSessionSummary> = runSuspendCatching {
        hostRepository.requireHost()
        val response = api.getOrchestratorSession()
        if (response.code() == 401) throw UnauthorizedSessionException()
        val sessionDto = response.body()?.session
        if (!response.isSuccessful || sessionDto == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "대화를 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        DeskMappers.mapProjectSession(sessionDto)
    }

    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = runSuspendCatching {
        fetchSessionDetailWithSnapshot(hostRepository, api, sessionCache, sessionId)
    }

    override suspend fun loadModels(sessionId: String): Result<List<ChatModelOption>> = runSuspendCatching {
        hostRepository.requireHost()
        api.getSessionChatModels(sessionId).chatModels()
    }

    override suspend fun send(
        sessionId: String?,
        text: String,
        selection: ChatModelOption?,
    ): Result<HomeInstructionReceipt> = send(sessionId, text, selection, emptyList())

    override suspend fun send(
        sessionId: String?,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<HomeInstructionReceipt> = runSuspendCatching {
        val body = dispatchSessionTurn(hostRepository, text, selection, attachments) { request ->
            api.sendOrchestratorMessage(request)
        }
        HomeInstructionReceipt(
            status = body.status,
            sessionId = body.sessionId?.takeIf { it.isNotBlank() } ?: sessionId,
        )
    }

    override suspend fun sendHomeProjectRequest(
        input: HomeProjectRequestInput,
    ): Result<HomeProjectRequestResult> = runSuspendCatching {
        requireWritableHost(hostRepository)
        val content = input.content.trim()
        require(content.isNotEmpty()) { "메시지를 입력하세요" }
        val targetProjectId = input.targetProjectId?.trim()?.takeIf { it.isNotEmpty() }
        val projectName = input.projectName?.trim()?.takeIf { it.isNotEmpty() }
        require(targetProjectId != null || projectName != null) { "프로젝트를 지정해 주세요" }
        val dto = HomeProjectRequestDto(
            content = content,
            targetProjectId = targetProjectId,
            projectName = projectName,
            targetEpoch = input.targetEpoch?.trim()?.takeIf { it.isNotEmpty() },
            homeMessageId = input.homeMessageId?.trim()?.takeIf { it.isNotEmpty() },
            requestId = input.requestId?.trim()?.takeIf { it.isNotEmpty() },
            whenBusy = input.whenBusy?.trim()?.takeIf { it.isNotEmpty() },
        )
        val response = api.sendHomeProjectRequest(dto)
        decodeHomeProjectResponse(response, "프로젝트 요청을 전달하지 못했습니다")
    }

    override suspend fun confirmHomeProjectRequest(
        bindingId: String,
        input: ConfirmHomeProjectRequestInput,
    ): Result<HomeProjectRequestResult> = runSuspendCatching {
        requireWritableHost(hostRepository)
        val cleanBindingId = bindingId.trim()
        require(
            cleanBindingId.isNotEmpty() &&
                cleanBindingId != "." &&
                !cleanBindingId.contains('/') &&
                !cleanBindingId.contains('\\') &&
                !cleanBindingId.contains("..") &&
                cleanBindingId.none { it.isWhitespace() || it == '\u0000' },
        ) { "올바르지 않은 요청 식별자입니다" }
        val content = input.content.trim()
        val targetProjectId = input.targetProjectId.trim()
        val targetEpoch = input.targetEpoch.trim()
        require(content.isNotEmpty()) { "메시지를 입력하세요" }
        require(targetProjectId.isNotEmpty() && targetEpoch.isNotEmpty()) { "대상 프로젝트 정보가 비어 있습니다" }
        val dto = ConfirmHomeProjectRequestDto(
            content = content,
            targetProjectId = targetProjectId,
            targetEpoch = targetEpoch,
        )
        val response = api.confirmHomeProjectRequest(cleanBindingId, dto)
        decodeHomeProjectResponse(response, "프로젝트 확정에 실패했습니다")
    }
}

@Singleton
class SharedPrefsNotificationReadStore @Inject constructor(
    @ApplicationContext context: Context,
) : NotificationReadStore {
    private val prefs = context.getSharedPreferences("agentflow_notification_cursor", Context.MODE_PRIVATE)
    private val state = MutableStateFlow(prefs.getLong(KEY, 0L))
    override val lastReadEpochMs: StateFlow<Long> = state.asStateFlow()

    override fun markAllRead(nowEpochMs: Long) {
        prefs.edit().putLong(KEY, nowEpochMs).apply()
        state.value = nowEpochMs
    }

    private companion object {
        const val KEY = "last_read_epoch_ms"
    }
}

@Singleton
class SessionRecoveryRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : SessionRecoveryRepository {

    override suspend fun loadResumableSessions(): Result<List<ResumableSession>> = runSuspendCatching {
        hostRepository.requireHost()
        val response = api.getResumableSessions()
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 404 || response.code() == 405) return@runSuspendCatching emptyList()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapInvalidDateTimeError(err?.code)
                    ?: err?.message?.takeIf { it.isNotBlank() }
                    ?: "중단된 대화 목록을 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        body.sessions.filter { it.id.isNotBlank() }.map(DeskMappers::mapResumableSession)
    }

    override suspend fun resumeSession(sessionId: String): Result<ResumeRecoveryResult> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 보기만 권한에서는 대화를 재개할 수 없습니다 (mobile_readonly)")
        }
        val response = api.resumeSessionRecovery(sessionId, EmptyJsonBodyDto())
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            val code = err?.code
            throw IllegalStateException(
                mapInvalidDateTimeError(code)
                    ?: when (code) {
                        "mobile_scope_denied", "mobile_readonly", "mobile_forbidden" ->
                            "거부 — 보기만 권한에서는 대화를 재개할 수 없습니다 ($code)"
                        "session_not_found" -> "재개할 대화를 찾을 수 없습니다 ($code)"
                        "host_boot_hold" -> "재개 대기 중에는 대화를 다시 시작할 수 없습니다 ($code)"
                        else -> err?.message?.takeIf { it.isNotBlank() }
                            ?: "대화 복구를 시작하지 못했습니다 (HTTP ${response.code()})"
                    },
            )
        }
        DeskMappers.mapResumeRecovery(body, sessionId)
    }
}

@Singleton
class ProjectSessionRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val conflictApi: WorktreeConflictApi?,
    private val sessionCache: SessionDetailCache = SessionDetailCache(ActiveHostRegistry()),
) : ProjectSessionRepository {

    constructor(hostRepository: HostConnectionRepository, api: AgentFlowApiService) : this(hostRepository, api, null)

    override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = runSuspendCatching {
        fetchSessionDetailWithSnapshot(hostRepository, api, sessionCache, sessionId)
    }

    override suspend fun loadSessionAround(sessionId: String, itemId: String): Result<ProjectSessionDetail> = runSuspendCatching {
        hostRepository.requireHost()
        val body = sessionBody(api.getSessionWindow(sessionId, itemId))
        val queuedMessages = try {
            val queueResponse = api.getSessionQueue(sessionId)
            if (queueResponse.code() == 401) throw UnauthorizedSessionException()
            queueResponse.takeIf { it.isSuccessful }?.body()?.messages.orEmpty()
        } catch (e: CancellationException) {
            throw e
        } catch (e: UnauthorizedSessionException) {
            throw e
        } catch (_: Throwable) {
            emptyList()
        }
        withLinkedCardState(api, sessionCache, DeskMappers.mapSessionWindow(body, sessionId, queuedMessages))
    }

    override suspend fun loadEarlierTurns(
        sessionId: String,
        beforeTurnId: String?,
        turns: Int,
    ): Result<ProjectSessionDetail> = runSuspendCatching {
        hostRepository.requireHost()
        val body = sessionBody(
            api.getSessionEarlierTurns(
                sessionId = sessionId,
                turns = turns.coerceIn(1, 50),
                beforeTurnId = beforeTurnId?.takeIf { it.isNotBlank() },
                countEarlier = true,
            ),
        )
        DeskMappers.mapSessionWindow(body, sessionId)
    }

    override suspend fun loadWorktreeConflicts(
        projectId: String,
        sessionId: String,
    ): Result<List<WorktreeConflictNotice>> = runSuspendCatching {
        hostRepository.requireHost()
        val response = conflictApi?.getWorktreeConflicts(projectId)
        check(response == null || response.isSuccessful || response.code() == 404) { "worktree-conflicts HTTP ${response?.code()}" }
        response?.body()?.takeIf { response.isSuccessful }?.conflicts.orEmpty().mapNotNull { pair ->
            val other = when (sessionId) {
                pair.sessionA.id -> pair.sessionB
                pair.sessionB.id -> pair.sessionA
                else -> return@mapNotNull null
            }
            WorktreeConflictNotice(
                otherSessionId = other.id,
                otherTitle = other.title.ifBlank { "이름 없는 대화" },
                sameWorktree = pair.sameWorktree,
                paths = pair.overlappingPaths.toImmutableList(),
                totalPaths = maxOf(pair.overlappingCount, pair.overlappingPaths.size),
            )
        }
    }

    override suspend fun loadModels(sessionId: String) = runSuspendCatching {
        hostRepository.requireHost()
        api.getSessionChatModels(sessionId).chatModels()
    }

    override suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
    ): Result<String> = sendMessage(sessionId, text, selection, emptyList())

    override suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<String> = sendMessage(
        sessionId = sessionId,
        text = text,
        selection = selection,
        attachments = attachments,
        quoteRefs = emptyList(),
        excludeMemoryIds = emptyList(),
        clientMessageId = null,
    )

    override suspend fun sendMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        quoteRefs: List<com.agentflow.mobile.core.model.QuoteRef>,
        excludeMemoryIds: List<String>,
        clientMessageId: String?,
    ): Result<String> = deliverMessage(
        sessionId,
        text,
        selection,
        attachments,
        quoteRefs,
        excludeMemoryIds,
        clientMessageId,
    ).map { it.status }

    override suspend fun deliverMessage(
        sessionId: String,
        text: String,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        quoteRefs: List<com.agentflow.mobile.core.model.QuoteRef>,
        excludeMemoryIds: List<String>,
        clientMessageId: String?,
    ): Result<SentMessage> = runSuspendCatching {
        val validatedQuotes = com.agentflow.mobile.core.model.ConversationRecallPolicy.validateQuoteRefsForSend(quoteRefs)
        val validatedExcludes = com.agentflow.mobile.core.model.ConversationRecallPolicy.validateExcludeMemoryIds(excludeMemoryIds)
        val usesRecall = validatedQuotes.isNotEmpty() || validatedExcludes.isNotEmpty()
        dispatchSessionTurn(
            hostRepository = hostRepository,
            text = text,
            selection = selection,
            attachments = attachments,
            quoteRefs = validatedQuotes,
            excludeMemoryIds = validatedExcludes,
            clientMessageId = clientMessageId,
            classifyRecallSend = usesRecall,
        ) { request ->
            api.sendSessionMessage(sessionId, request)
        }.let { SentMessage(it.status, it.sessionId) }
    }

    override suspend fun interruptSession(sessionId: String): Result<String> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 보기만 권한에서는 실행을 중단할 수 없습니다")
        }
        val response = api.interruptSession(sessionId, EmptyJsonBodyDto())
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "실행을 중단하지 못했습니다 (HTTP ${response.code()})",
            )
        }
        body.status
    }

    override suspend fun sendQueuedMessageNow(sessionId: String, messageId: String): Result<Unit> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("보기만 권한에서는 대기 말을 바로 보낼 수 없어요.")
        }
        val response = api.sendQueuedMessageNow(sessionId, messageId, EmptyJsonBodyDto())
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) {
            val err = parseApiError(response.errorBody()?.string())
            val serverMessage = err?.message?.trim()?.takeIf { it.isNotEmpty() }
            val message = when {
                response.code() == 409 && err?.code == "already_sent" -> "이미 보냈거나 지운 말이에요."
                serverMessage != null -> serverMessage
                response.code() == 403 -> "이 대기 말을 바로 보낼 권한이 없어요."
                response.code() == 404 -> "대기 말이나 대화를 찾을 수 없어요."
                else -> "대기 말을 바로 보내지 못했어요 (HTTP ${response.code()})"
            }
            throw SessionDetailFetchException(
                httpStatus = response.code(),
                errorCode = err?.code,
                message = message,
            )
        }
    }

    override suspend fun cancelQueuedMessage(sessionId: String, messageId: String): Result<Unit> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("보기만 권한에서는 대기 말을 취소할 수 없어요.")
        }
        val response = api.deleteQueuedMessage(sessionId, messageId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) {
            val err = parseApiError(response.errorBody()?.string())
            val serverMessage = err?.message?.trim()?.takeIf { it.isNotEmpty() }
            val message = when {
                response.code() == 409 && err?.code == "already_sent" -> "이미 보냈거나 지운 말이에요."
                serverMessage != null -> serverMessage
                response.code() == 403 -> "이 대기 말을 취소할 권한이 없어요."
                response.code() == 404 -> "대기 말이나 대화를 찾을 수 없어요."
                else -> "대기 말을 취소하지 못했어요 (HTTP ${response.code()})"
            }
            throw SessionDetailFetchException(
                httpStatus = response.code(),
                errorCode = err?.code,
                message = message,
            )
        }
    }

    override suspend fun stopSubagent(
        sessionId: String,
        itemId: String,
        controlId: String,
    ): Result<SubagentStopResult> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw SubagentStopException(
                kind = SubagentStopErrorKind.FORBIDDEN,
                httpCode = 403,
                errorCode = "forbidden",
                message = formatSubagentStopErrorKo(SubagentStopErrorKind.FORBIDDEN),
            )
        }
        val trimmedSessionId = sessionId.trim()
        val trimmedItemId = itemId.trim()
        if (
            trimmedSessionId.isEmpty() ||
            trimmedItemId.isEmpty() ||
            controlId.isEmpty() ||
            controlId.trim() != controlId ||
            controlId == trimmedSessionId
        ) {
            throw SubagentStopException(
                kind = SubagentStopErrorKind.INVALID_REQUEST,
                httpCode = 400,
                errorCode = "invalid_request",
                message = formatSubagentStopErrorKo(SubagentStopErrorKind.INVALID_REQUEST),
            )
        }
        val response = api.stopSubagent(
            sessionId = trimmedSessionId,
            request = StopSubagentRequestDto(
                itemId = trimmedItemId,
                controlId = controlId,
            ),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 202) {
            val status = SubagentStopOutcomeStatus.fromWire(response.body()?.status)
            return@runSuspendCatching SubagentStopResult(status = status)
        }
        val err = parseApiError(response.errorBody()?.string())
        val code = err?.code?.trim()?.lowercase()
        val kind = when (response.code()) {
            403 -> SubagentStopErrorKind.FORBIDDEN
            404 -> SubagentStopErrorKind.NOT_FOUND
            400 -> SubagentStopErrorKind.INVALID_REQUEST
            409 -> if (code == "subagent_not_controllable") {
                SubagentStopErrorKind.NOT_CONTROLLABLE
            } else {
                SubagentStopErrorKind.STALE
            }
            503 -> SubagentStopErrorKind.RUNNER_UNAVAILABLE
            500 -> SubagentStopErrorKind.DATABASE_ERROR
            else -> SubagentStopErrorKind.OTHER
        }
        throw SubagentStopException(
            kind = kind,
            httpCode = response.code(),
            errorCode = err?.code,
            message = formatSubagentStopErrorKo(
                kind = kind,
                fallback = err?.message?.takeIf { it.isNotBlank() }
                    ?: "하위 에이전트를 중지하지 못했습니다 (HTTP ${response.code()})",
            ),
        )
    }

    override suspend fun createSideChat(
        parentSessionId: String,
        question: String,
    ): Result<ProjectSessionSummary> = runSuspendCatching {
        requireWritableHost(hostRepository)
        val response = api.createSideChat(
            sessionId = parentSessionId,
            body = com.agentflow.mobile.core.network.dto.SideChatRequestDto(question = question),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                com.agentflow.mobile.core.model.serverErrorMessageKo(err?.code, err?.message)
                    ?: "잠깐 물어보기를 보내지 못했어요 (HTTP ${response.code()})",
            )
        }
        val mapped = body.session?.let { DeskMappers.mapProjectSession(it) }
            ?: ProjectSessionSummary(
                sessionId = body.sessionId,
                projectId = "",
                title = question.take(40),
                status = "running",
                parentSessionId = parentSessionId,
                forkKind = "side_chat",
            )
        mapped
    }
}

private suspend fun fetchSessionDetailWithSnapshot(
    hostRepository: HostConnectionRepository,
    api: AgentFlowApiService,
    cache: SessionDetailCache,
    sessionId: String,
): ProjectSessionDetail {
    hostRepository.requireHost()
    val detail = cache.details.revalidate(
        key = cache.binding()?.let { SessionDetailCache.Key(it, sessionId) },
        fetch = {
            api.getSessionEarlierTurns(
                sessionId = sessionId,
                turns = 20,
                beforeTurnId = null,
                countEarlier = true,
            )
        },
        fetchIfNoneMatch = { etag ->
            api.getSessionEarlierTurnsIfNoneMatch(
                sessionId = sessionId,
                ifNoneMatch = etag,
                turns = 20,
                beforeTurnId = null,
                countEarlier = true,
            )
        },
        weigh = { response -> response.raw().body?.contentLength()?.takeIf { it >= 0L } ?: Long.MAX_VALUE },
        decode = { response -> DeskMappers.mapSessionWindow(sessionBody(response), sessionId) },
    )
    val queuedMessages = try {
        val queueResponse = api.getSessionQueue(sessionId)
        if (queueResponse.code() == 401) throw UnauthorizedSessionException()
        queueResponse.takeIf { it.isSuccessful }?.body()?.messages.orEmpty()
    } catch (e: CancellationException) {
        throw e
    } catch (e: UnauthorizedSessionException) {
        throw e
    } catch (_: Throwable) {
        emptyList()
    }
    val mappedQueued = DeskMappers.mapSessionDetail(
        com.agentflow.mobile.core.network.dto.SessionDetailResponseDto(queuedMessages = queuedMessages),
        sessionId,
    ).queuedMessages
    return withLinkedCardState(api, cache, detail.copy(queuedMessages = mappedQueued))
}

private fun <T> sessionBody(response: retrofit2.Response<T>): T {
    if (response.code() == 401) throw UnauthorizedSessionException()
    val body = response.body()
    if (!response.isSuccessful || body == null) {
        val err = parseApiError(response.errorBody()?.string())
        throw com.agentflow.mobile.core.model.SessionDetailFetchException(
            httpStatus = response.code(),
            errorCode = err?.code,
            message = err?.message?.takeIf { it.isNotBlank() }
                ?: "대화를 불러오지 못했습니다 (HTTP ${response.code()})",
        )
    }
    return body
}

private suspend fun withLinkedCardState(
    api: AgentFlowApiService,
    cache: SessionDetailCache,
    detail: ProjectSessionDetail,
): ProjectSessionDetail {
    val afRun = detail.session.afRun?.takeIf { it.isNotBlank() }
        ?: return detail.copy(hasResolvedCardState = detail.session.linkedCardState != null)
    val cardStates = try {
        cache.cardStates.revalidate(
            key = cache.binding(),
            fetch = { api.getSnapshot() },
            fetchIfNoneMatch = { etag -> api.getSnapshotIfNoneMatch(etag) },
            decode = { response ->
                DeskMappers.mapAfRunCardStates(checkNotNull(response.body()?.takeIf { response.isSuccessful }).af)
            },
        )
    } catch (e: CancellationException) {
        throw e
    } catch (_: Throwable) {
        return detail.copy(hasResolvedCardState = detail.session.linkedCardState != null)
    }
    return detail.copy(
        session = detail.session.copy(linkedCardState = cardStates[afRun]),
        hasResolvedCardState = true,
    )
}

private fun requireWritableHost(hostRepository: HostConnectionRepository) {
    val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
    if (!MobileScope.isMobileOwner(active.scope)) {
        throw IllegalStateException("거부 — 보기만 권한에서는 메시지를 보낼 수 없습니다")
    }
}

private fun decodeHomeProjectResponse(
    response: retrofit2.Response<HomeProjectRequestResponseDto>,
    fallbackError: String,
): HomeProjectRequestResult {
    if (response.code() == 401) throw UnauthorizedSessionException()
    val body = response.body()
    if (!response.isSuccessful || body == null) {
        val err = parseApiError(response.errorBody()?.string())
        throw IllegalStateException(
            com.agentflow.mobile.core.model.formatHomeProjectRequestErrorKo(
                code = err?.code,
                rawMessage = err?.message,
                fallback = "$fallbackError (HTTP ${response.code()})",
            ),
        )
    }
    return when (body.kind.trim()) {
        "ambiguous_project_target" -> {
            val bindingId = body.bindingId.trim()
            require(bindingId.isNotEmpty()) { "확인 식별자가 비어 있습니다" }
            val candidates = body.candidates.map { candidate ->
                val projectId = candidate.projectId.trim()
                val projectName = (candidate.projectName ?: candidate.name)?.trim().orEmpty()
                val targetEpoch = candidate.targetEpoch.trim()
                require(projectId.isNotEmpty() && projectName.isNotEmpty() && targetEpoch.isNotEmpty()) {
                    "후보 프로젝트 정보가 올바르지 않습니다"
                }
                HomeProjectCandidate(
                    projectId = projectId,
                    projectName = projectName,
                    targetEpoch = targetEpoch,
                )
            }
            HomeProjectRequestResult.Ambiguous(
                bindingId = bindingId,
                homeMessageId = body.homeMessageId.trim(),
                reason = body.reason?.trim()?.takeIf { it.isNotEmpty() } ?: "no_match",
                candidates = candidates,
                wakes = body.wakes,
            )
        }
        "delivered" -> {
            val projectId = body.projectId?.trim().orEmpty()
            val sessionId = body.sessionId?.trim().orEmpty()
            require(projectId.isNotEmpty() && sessionId.isNotEmpty()) {
                "전달 응답에 프로젝트 또는 세션 ID가 없습니다"
            }
            HomeProjectRequestResult.Delivered(
                bindingId = body.bindingId.trim(),
                homeMessageId = body.homeMessageId.trim(),
                projectId = projectId,
                sessionId = sessionId,
            )
        }
        else -> throw IllegalStateException("알 수 없는 응답 형식입니다 (${body.kind})")
    }
}

private suspend fun dispatchSessionTurn(
    hostRepository: HostConnectionRepository,
    text: String,
    selection: ChatModelOption?,
    attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft> = emptyList(),
    quoteRefs: List<com.agentflow.mobile.core.model.QuoteRef> = emptyList(),
    excludeMemoryIds: List<String> = emptyList(),
    clientMessageId: String? = null,
    classifyRecallSend: Boolean = false,
    call: suspend (SendMessageRequestDto) -> retrofit2.Response<SendMessageResponseDto>,
): SendMessageResponseDto {
    requireWritableHost(hostRepository)
    val trimmed = text.trim()
    require(trimmed.isNotEmpty() || attachments.isNotEmpty()) { "메시지를 입력하세요" }
    val uploadAttachments = attachments
        .takeIf { it.isNotEmpty() }
        ?.map {
            com.agentflow.mobile.core.network.dto.ChatAttachmentUploadDto(
                name = it.name,
                mimeType = it.mimeType,
                dataBase64 = it.dataBase64,
            )
        }
    val quoteRefDtos = quoteRefs
        .takeIf { it.isNotEmpty() }
        ?.map {
            com.agentflow.mobile.core.network.dto.QuoteRefDto(
                sessionId = it.sessionId,
                itemId = it.itemId,
                contentRevision = it.contentRevision,
                contentSha256 = it.contentSha256,
            )
        }
    val cleanExcludes = excludeMemoryIds.takeIf { it.isNotEmpty() }
    val cleanClientMessageId = clientMessageId?.trim()?.takeIf { it.isNotEmpty() }
    val response = call(
        SendMessageRequestDto(
            input = SendMessageInputDto(trimmed, uploadAttachments),
            modelSelection = selection?.toSelectionDto(),
            quoteRefs = quoteRefDtos,
            excludeMemoryIds = cleanExcludes,
            clientMessageId = cleanClientMessageId,
            serviceTier = selection?.serviceTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" },
        ),
    )
    if (response.code() == 401) throw UnauthorizedSessionException()
    if (!response.isSuccessful) {
        val err = parseApiError(response.errorBody()?.string())
        if ((classifyRecallSend || err?.code == "idempotency_key_conflict") &&
            com.agentflow.mobile.core.model.ConversationRecallPolicy.isRecallSpecificErrorCode(
                code = err?.code,
                capability = err?.capability,
            )
        ) {
            throw com.agentflow.mobile.core.model.ConversationRecallApiException(
                statusCode = response.code(),
                code = err?.code?.takeIf { it.isNotBlank() } ?: "http_${response.code()}",
                serverMessage = err?.message?.takeIf { it.isNotBlank() } ?: "HTTP ${response.code()}",
                capability = err?.capability?.takeIf { it.isNotBlank() },
                reason = err?.reason?.takeIf { it.isNotBlank() },
            )
        }
        if (response.code() == 403) {
            throw com.agentflow.mobile.core.model.SessionSendException(
                httpStatus = 403,
                errorCode = err?.code,
                message = err?.message?.takeIf { it.isNotBlank() }
                    ?: "거부 — 읽기 전용 세션에서는 메시지를 보낼 수 없습니다 (HTTP 403)",
            )
        }
        throw com.agentflow.mobile.core.model.SessionSendException(
            httpStatus = response.code(),
            errorCode = err?.code,
            message = err?.message?.takeIf { it.isNotBlank() }
                ?: "메시지를 보내지 못했습니다 (HTTP ${response.code()})",
        )
    }
    return response.body() ?: SendMessageResponseDto()
}
