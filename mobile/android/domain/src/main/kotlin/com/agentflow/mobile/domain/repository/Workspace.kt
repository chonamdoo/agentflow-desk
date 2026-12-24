package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.WORK_TASKS_NOT_STOPPED_KO

data class ImageEngine(val id: String, val label: String, val available: Boolean, val active: Boolean)
data class TranscriptHit(val sessionId: String, val snippet: String, val itemId: String)
enum class AnswerTonePreset(val wire: String, val label: String, val detail: String) {
    DEFAULT("default", "쉬운 설명 · 간결체", "쉬운 말로 짧게 답해요. 기본값이에요."),
    CONCISE("concise", "실용 · 핵심형", "결론, 근거, 다음 행동만 답해요."),
    FRIENDLY("friendly", "친근 · 협업형", "부드러운 말투로 맥락과 선택지를 함께 알려 줘요."),
    CUSTOM("custom", "직접 입력", "내가 적은 말투로 답해요."),
    NONE("none", "사용 안 함", "말투를 따로 정하지 않아요."),
}

data class AnswerTone(val preset: AnswerTonePreset, val customText: String) {
    companion object {
        const val MAX_CUSTOM_CHARS = 4000
    }
}

data class IdleCompaction(val enabled: Boolean, val minUsedPercent: Int) {
    companion object {
        val PERCENT_RANGE = 40..90
    }
}

data class CompactionPolicy(val autoPercent: Int?, val idle: IdleCompaction?) {
    companion object {
        val PERCENT_RANGE = 1..100
    }
}

sealed interface CompactionChange {
    data class Auto(val percent: Int?) : CompactionChange
    data class IdleEnabled(val enabled: Boolean) : CompactionChange
    data class IdlePercent(val percent: Int) : CompactionChange
}

data class WorkspacePage<T>(val records: List<T>, val cursor: String?)

enum class OpenTasksChoice { KEEP, STOP }

class TasksNotStoppedException(val openCount: Int) : Exception(WORK_TASKS_NOT_STOPPED_KO)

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
    ) : WorkspaceEdit
    data class Rename(val session: String, val title: String) : WorkspaceEdit
    data class Archive(val session: String, val restore: Boolean, val openTasks: OpenTasksChoice? = null) : WorkspaceEdit
    data class DailyAlert(val limit: Double) : WorkspaceEdit
    data class Account(val provider: ProviderId, val label: String) : WorkspaceEdit
    data class Image(val engine: String) : WorkspaceEdit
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

sealed interface ProjectQuery {
    data class Note(val text: String? = null, val expected: String? = null) : ProjectQuery
    data class Session(val id: String, val git: Boolean) : ProjectQuery
}

interface Workspace {
    suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord>
    suspend fun catalog(host: HostProfile): Result<List<CatalogTool>>
    suspend fun installs(host: HostProfile): Result<List<InstalledTool>>
    suspend fun connectors(host: HostProfile): Result<List<com.agentflow.mobile.core.model.ConnectorHealthSummary>>
    suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>>
    suspend fun channelPairings(host: HostProfile): Result<ChannelPairingsOverview> =
        Result.success(ChannelPairingsOverview())
    suspend fun flowRuns(host: HostProfile): Result<List<com.agentflow.mobile.core.model.WorkflowRunSummary>>
    suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>>
    suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>>
    suspend fun answerTone(host: HostProfile): Result<AnswerTone?>
    suspend fun changeAnswerTone(host: HostProfile, tone: AnswerTone): Result<AnswerTone>
    suspend fun limitRetry(host: HostProfile): Result<Boolean?>
    suspend fun changeLimitRetry(host: HostProfile, enabled: Boolean): Result<Boolean>
    suspend fun compaction(host: HostProfile): Result<CompactionPolicy>
    suspend fun changeCompaction(host: HostProfile, change: CompactionChange): Result<CompactionPolicy>
    suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>>
    suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>>
    suspend fun vision(host: HostProfile, project: String): Result<String>
    suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String>
    suspend fun archiveSession(
        host: HostProfile,
        session: String,
        openTasks: OpenTasksChoice? = null,
    ): Result<SessionArchive> =
        edit(host, WorkspaceEdit.Archive(session, restore = false, openTasks = openTasks)).map { SessionArchive(it, null) }
}
