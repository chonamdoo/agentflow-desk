package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.FavoriteModel
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.SessionCheckpoint
import com.agentflow.mobile.core.model.SessionDerivedContext
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionPromoteOutcome
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionRestoreOutcome
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.core.model.StarterIssueItem

enum class ResponseStylePreset(val wire: String, val labelKo: String) {
    DEFAULT("default", "쉬운 설명 · 간결체"),
    CONCISE("concise", "짧고 핵심만"),
    FRIENDLY("friendly", "친근한 설명"),
    CUSTOM("custom", "직접 쓰기"),
    NONE("none", "끔");

    companion object {
        const val CUSTOM_MAX_CHARS = 4000
        fun fromWire(value: String?): ResponseStylePreset? = entries.firstOrNull { it.wire == value }
    }
}

data class DeskGeneralSettings(
    val responseStylePreset: String?,
    val responseStyleCustomText: String = "",
    val autoCompactThresholdPercent: Int? = null,
    val ownerAutonomyCap: String? = null,
    val unattendedAutonomyCap: String? = null,
    val defaultAutonomy: String? = null,
)

data class ImageEngine(val id: String, val label: String, val available: Boolean, val active: Boolean)
data class TranscriptHit(val sessionId: String, val snippet: String, val itemId: String)
data class WorkspacePage<T>(val records: List<T>, val cursor: String?)

sealed interface WorkspaceEdit {
    data class Add(val name: String, val path: String) : WorkspaceEdit
    data class Pin(val project: String, val pinned: Boolean) : WorkspaceEdit
    data class Name(val project: String, val name: String) : WorkspaceEdit
    data class Defaults(val project: String, val branch: String, val selection: ChatModelOption?, val changeModel: Boolean) : WorkspaceEdit
    data class Vision(val project: String, val text: String) : WorkspaceEdit
    data class Git(val project: String, val disconnect: Boolean) : WorkspaceEdit
    data class Start(
        val project: RegisteredProject,
        val title: String,
        val provider: String? = null,
        val accountId: String? = null,
        val issue: StarterIssueItem? = null,
        val workKey: String? = null,
        val serviceTier: String? = null,
    ) : WorkspaceEdit
    data class ServiceTier(val session: String, val serviceTier: String?) : WorkspaceEdit
    data class Rename(val session: String, val title: String) : WorkspaceEdit
    data class Archive(val session: String, val restore: Boolean) : WorkspaceEdit
    data class DailyAlert(val limit: Double) : WorkspaceEdit
    data class Account(val provider: ProviderId, val label: String) : WorkspaceEdit
    data class Image(val engine: String) : WorkspaceEdit
    data class ResponseStyle(val preset: String, val customText: String) : WorkspaceEdit
    data class AutoCompact(val thresholdPercent: Int?) : WorkspaceEdit
    data class Favorite(val target: FavoriteModel, val starred: Boolean) : WorkspaceEdit
}

data class CatalogTool(val id: String, val title: String, val summary: String, val publisher: String, val transport: String, val risk: String)
data class InstalledTool(val id: String, val catalogId: String, val title: String, val enabled: Boolean, val tested: Boolean?, val botCount: Int)
data class ChannelTicket(val provider: String, val expiresAt: String, val used: Boolean)

enum class ChannelPairingKind {
    TELEGRAM,
    SLACK,
    DISCORD,
    WHATSAPP,
    MATRIX,
    WEBHOOK,
    UNKNOWN,
}

enum class ChannelPairingStatus {
    PENDING,
    CONNECTED,
    OWNER_CONNECTED,
}

enum class ChannelPairingScope {
    BOARD_READ,
    REQUEST_START,
    ACTION_APPROVE,
    RUN_ABORT,
    OTHER,
}

data class ChannelPairingItem(
    val kind: ChannelPairingKind,
    val status: ChannelPairingStatus,
    val scopes: List<ChannelPairingScope> = emptyList(),
    val allowedProjectCount: Int = 0,
    val expiresAtEpochMs: Long? = null,
)

data class ChannelPairingsOverview(
    val pending: List<ChannelPairingItem> = emptyList(),
    val connected: List<ChannelPairingItem> = emptyList(),
) {
    val isEmpty: Boolean
        get() = pending.isEmpty() && connected.isEmpty()
}

data class BotFlow(val name: String, val description: String, val enabled: Boolean)

sealed interface ProjectRecord {
    data class Note(val text: String) : ProjectRecord
    data class Git(val branch: String?, val ahead: Int, val behind: Int, val files: List<String>, val truncated: Boolean) : ProjectRecord
    data class Commands(val events: List<CommandEvent>) : ProjectRecord
}

data class CommandEvent(val time: String?, val exitCode: Int?)

data class CodingFlow(
    val id: String,
    val selector: String,
    val label: String,
    val summary: String,
    val readOnly: Boolean,
    val cloneable: Boolean,
    val yaml: String,
    val cloneYaml: String = "",
    val sha256: String,
    val valid: Boolean,
    val selectable: Boolean = true,
    val blockedReason: String = "",
)

data class ProjectPullRequest(
    val id: String,
    val number: Int,
    val title: String,
    val state: String,
    val headBranch: String,
    val baseBranch: String,
    val headSha: String,
    val checks: String,
    val mergeable: String,
)

sealed interface DeliveryAction {
    data class Commit(val session: String, val message: String) : DeliveryAction
    data class Push(val session: String) : DeliveryAction
    data class SyncPullRequests(val project: String) : DeliveryAction
    data class Merge(val project: String, val pullRequest: String, val headSha: String) : DeliveryAction
}

sealed interface ProjectQuery {
    data class Note(val text: String? = null, val expected: String? = null) : ProjectQuery
    data class Session(val id: String, val git: Boolean) : ProjectQuery
}

data class QueuedSummary(val total: Int = 0, val held: Int = 0)

interface Workspace {
    suspend fun codingFlows(host: HostProfile, project: String): Result<List<CodingFlow>> =
        Result.failure(UnsupportedOperationException())

    suspend fun saveCodingFlow(
        host: HostProfile,
        project: String,
        id: String,
        yaml: String,
        expectedSha256: String?,
    ): Result<Unit> = Result.failure(UnsupportedOperationException())

    suspend fun startCodingFlow(
        host: HostProfile,
        project: String,
        title: String,
        task: String,
        selector: String,
        requestId: String,
    ): Result<Unit> = Result.failure(UnsupportedOperationException())

    suspend fun pullRequests(host: HostProfile, project: String): Result<List<ProjectPullRequest>> =
        Result.failure(UnsupportedOperationException())

    suspend fun pullRequest(host: HostProfile, project: String, id: String): Result<ProjectPullRequest> =
        Result.failure(UnsupportedOperationException())

    suspend fun deliver(host: HostProfile, action: DeliveryAction): Result<Unit> =
        Result.failure(UnsupportedOperationException())

    suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord>
    suspend fun catalog(host: HostProfile): Result<List<CatalogTool>>
    suspend fun installs(host: HostProfile): Result<List<InstalledTool>>
    suspend fun connectors(host: HostProfile): Result<List<com.agentflow.mobile.core.model.ConnectorHealthSummary>>
    suspend fun connectionsCapabilities(host: HostProfile): Result<com.agentflow.mobile.core.model.ConnectionsCapabilities> =
        Result.failure(UnsupportedOperationException("연결 기능 정보를 불러오지 못했습니다."))
    suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>>
    suspend fun channelPairings(host: HostProfile): Result<ChannelPairingsOverview> =
        Result.success(ChannelPairingsOverview())
    suspend fun flowRuns(host: HostProfile): Result<List<com.agentflow.mobile.core.model.WorkflowRunSummary>>
    suspend fun flowRunSteps(host: HostProfile, runId: String): Result<com.agentflow.mobile.core.model.WorkflowRunStepsDetail> =
        Result.failure(UnsupportedOperationException("워크플로 단계 조회를 지원하지 않습니다."))
    suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>>
    suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>>
    suspend fun generalSettings(host: HostProfile): Result<DeskGeneralSettings> =
        Result.failure(UnsupportedOperationException("settings unavailable"))
    suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>>
    suspend fun search(
        host: HostProfile,
        query: String,
        project: String?,
        cursor: String?,
        speaker: String? = null,
        includeArchived: Boolean? = null,
    ): Result<WorkspacePage<TranscriptHit>> = search(host, query, project, cursor)
    suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>>
    suspend fun vision(host: HostProfile, project: String): Result<String>
    suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String>
    suspend fun archiveSession(host: HostProfile, session: String): Result<SessionArchive> =
        edit(host, WorkspaceEdit.Archive(session, restore = false)).map { SessionArchive(it, null) }
    suspend fun setSessionPinned(host: HostProfile, sessionId: String, pinned: Boolean): Result<String?> =
        Result.failure(UnsupportedOperationException("대화 고정을 지원하지 않습니다."))
    suspend fun queuedSummary(host: HostProfile, session: String): Result<QueuedSummary> =
        Result.success(QueuedSummary())
    suspend fun sessionDerivedContext(host: HostProfile): Result<SessionDerivedContext> =
        Result.failure(UnsupportedOperationException("지원하지 않는 기능입니다."))
    suspend fun sessionCheckpoints(host: HostProfile, sessionId: String): Result<List<SessionCheckpoint>> =
        Result.failure(UnsupportedOperationException("체크포인트 조회를 지원하지 않습니다."))
    suspend fun restoreSessionFiles(
        host: HostProfile,
        sessionId: String,
        request: SessionRestoreRequest,
    ): Result<SessionRestoreOutcome> =
        Result.failure(UnsupportedOperationException("체크포인트 복원을 지원하지 않습니다."))
    suspend fun promoteSession(
        host: HostProfile,
        sessionId: String,
        request: SessionPromoteRequest,
    ): Result<SessionPromoteOutcome> =
        Result.failure(UnsupportedOperationException("메모 승격을 지원하지 않습니다."))
    suspend fun refreshProviderModels(host: HostProfile, providerId: String): Result<Unit> =
        Result.failure(UnsupportedOperationException("모델 목록 새로 받기를 지원하지 않습니다."))
    suspend fun refreshProviderModelsDetail(
        host: HostProfile,
        providerId: String,
    ): Result<com.agentflow.mobile.core.model.ProviderDiscoveryInfo> =
        refreshProviderModels(host, providerId).map { com.agentflow.mobile.core.model.ProviderDiscoveryInfo(status = "live") }
    suspend fun providerModelsDiscovery(
        host: HostProfile,
    ): Result<Map<String, com.agentflow.mobile.core.model.ProviderDiscoveryInfo>> =
        Result.success(emptyMap())
    suspend fun sessionGithub(host: HostProfile, sessionId: String): Result<SessionGithubLinks> =
        Result.success(SessionGithubLinks())
}
