package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.WORK_TASKS_NOT_STOPPED_KO
import com.agentflow.mobile.core.network.api.WorkspaceApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.ChannelPairingsMapper
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.GitChange
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.AnswerTone
import com.agentflow.mobile.domain.repository.AnswerTonePreset
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.CompactionChange
import com.agentflow.mobile.domain.repository.CompactionPolicy
import com.agentflow.mobile.domain.repository.IdleCompaction
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.OpenTasksChoice
import com.agentflow.mobile.domain.repository.TasksNotStoppedException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.CommandEvent
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.Workspace
import dagger.Lazy
import kotlinx.serialization.json.intOrNull
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import java.io.IOException
import javax.inject.Inject
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import retrofit2.Response

class WorkspaceRepository @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val api: WorkspaceApi,
    private val sessionExpiry: SessionExpiry,
    private val notes: Lazy<WorkspaceNotes>,
) : Workspace {
    private val refusalJson = NetworkModule.provideJson()

    private class Rejected(message: String) : Exception(message)

    private suspend fun <T> request(
        host: HostProfile,
        write: Boolean = false,
        recheck: String = RECHECK_LIST,
        call: suspend (HostBinding) -> T,
    ): Result<T> {
        val endpoint = registry.snapshot()
        if (endpoint == null || endpoint.baseUrl != host.baseUrl || profiles.activeProfile.value != host) {
            return Result.failure(Rejected("연결을 확인하고 다시 시도하세요."))
        }
        if (sessionExpiry.isExpired(host)) return Result.failure(UnauthorizedSessionException())
        if (write && !MobileScope.isMobileOwner(host.scope)) return Result.failure(Rejected("읽기 전용 연결입니다."))
        return try {
            val result = call(endpoint.binding)
            if (registry.snapshot() !== endpoint || profiles.activeProfile.value != host) throw Rejected("연결된 기기가 바뀌었습니다.")
            Result.success(result)
        } catch (error: UnauthorizedSessionException) {
            if (registry.snapshot() === endpoint && profiles.activeProfile.value == host) {
                sessionExpiry.expire(host)
            }
            Result.failure(error)
        } catch (error: TasksNotStoppedException) {
            Result.failure(error)
        } catch (error: Rejected) {
            Result.failure(error)
        } catch (_: SerializationException) {
            Result.failure(Rejected("서버 응답을 확인할 수 없습니다. $recheck"))
        } catch (_: IOException) {
            Result.failure(Rejected("연결이 끊겼습니다. 다시 시도하기 전에 $recheck"))
        }
    }

    private fun <T> Response<T>.explainingRestoreRefusal(): Response<T> {
        if (code() != 409) return this
        val refusal = parseApiError(errorBody()?.string().orEmpty())
        if (refusal?.code == "worktree_identity_mismatch") throw Rejected("작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.")
        throw Rejected(refusal?.message?.takeIf { it.isNotBlank() } ?: "항목이 바뀌었습니다. 목록을 새로 고치세요.")
    }

    private fun <T> Response<T>.refusingUnstoppedTasks(): Response<T> {
        if (code() != 409) return this
        val body = errorBody()?.string().orEmpty()
        if (parseApiError(body)?.code != "work_tasks_not_stopped") return this
        val openCount = (refusalJson.parseToJsonElement(body).jsonObject["openCount"] as? JsonPrimitive)?.intOrNull
            ?: throw Rejected(WORK_TASKS_NOT_STOPPED_KO)
        throw TasksNotStoppedException(openCount)
    }

    private fun <T> Response<T>.value(recheck: String = RECHECK_LIST): T {
        if (isSuccessful) return body() ?: throw Rejected("서버에서 결과를 받지 못했습니다.")
        val refusal = errorBody()?.use { if (code() == 403) runCatching { it.string() }.getOrNull() else null }
        if (code() == 401) throw UnauthorizedSessionException()
        throw Rejected(when (code()) {
            403 -> refusal?.let(::parseApiError)?.message ?: "이 기기에는 권한이 없습니다."
            404, 409 -> "항목이 바뀌었습니다. $recheck"
            else -> "요청을 처리하지 못했습니다 (HTTP ${code()})."
        })
    }

    override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
        request(host, write = query is ProjectQuery.Note && query.text != null) { binding ->
            fun checkConnection() {
                val endpoint = registry.snapshot()
                if (endpoint == null || endpoint.binding !== binding || endpoint.isRevoked ||
                    endpoint.hostId != host.id || endpoint.pairedAtEpochMs != host.pairedAtEpochMs ||
                    profiles.activeProfile.value != host || sessionExpiry.isExpired(host) ||
                    host.id.isBlank() || host.pairedAtEpochMs <= 0 || project.isBlank() ||
                    MobileScope.fromWire(host.scope) !in setOf(MobileScope.MOBILE_STANDARD, MobileScope.MOBILE_READONLY)
                ) throw Rejected("연결을 다시 확인하세요.")
            }
            checkConnection()
            val record = when (query) {
                is ProjectQuery.Note -> try {
                    val saved = notes.get().access(noteSlot(host, project), query.text, query.expected, ::checkConnection)
                    ProjectRecord.Note(saved)
                } catch (_: IOException) {
                    throw Rejected("기기 메모를 확인할 수 없습니다. 내용을 복사한 뒤 다시 열어 주세요.")
                }
                is ProjectQuery.Session -> {
                    val id = query.id
                    if (id.isBlank() || id == "." || id == "..") throw Rejected("대화를 다시 선택하세요.")
                    val detail = api.session(binding, id).value()
                    checkConnection()
                    val session = detail.session
                    if (session == null || session.id != id || session.projectId != project || !session.archivedAt.isNullOrBlank()) {
                        throw Rejected("프로젝트 또는 대화가 바뀌었습니다. 목록을 새로 고치세요.")
                    }
                    if (query.git) {
                        val status = api.changes(binding, id).value()
                        ProjectRecord.Git(
                            branch = status.branch,
                            ahead = status.ahead,
                            behind = status.behind,
                            files = status.files.map { GitChange(it.status, it.path) },
                            truncated = status.truncated,
                            baseBranch = status.baseBranch,
                        )
                    } else {
                        ProjectRecord.Commands(detail.items.asReversed().mapNotNull { item ->
                            if (item.sessionId != id) return@mapNotNull null
                            val data = item.item as? JsonObject ?: return@mapNotNull null
                            val tool = data["kind"] == JsonPrimitive("tool_call") && data["toolKind"] == JsonPrimitive("command")
                            if (!tool && data["type"] != JsonPrimitive("command_execution")) return@mapNotNull null
                            val code = (data["exitCode"] ?: data["exit_code"]) as? JsonPrimitive
                            CommandEvent(item.createdAt ?: item.updatedAt, code?.intOrNull)
                        })
                    }
                }
            }
            checkConnection()
            record
        }

    override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) = request(host) {
        val page = api.search(it, query.trim(), project, cursor).value()
        WorkspacePage(page.hits.map { hit -> TranscriptHit(hit.sessionId, hit.snippet, hit.itemId) }, page.nextCursor)
    }

    override suspend fun archive(host: HostProfile, project: String, cursor: String?) = request(host) {
        val page = api.archive(it, project, cursor).value()
        WorkspacePage(page.sessions.filter { session -> session.projectId == project && !session.archivedAt.isNullOrBlank() }
            .map { session -> DeskMappers.mapProjectSession(session) }, page.nextCursor)
    }

    override suspend fun vision(host: HostProfile, project: String) = request(host) {
        val doc = api.vision(it, project).value()
        if (doc.projectId != project) throw Rejected("프로젝트가 바뀌었습니다.")
        doc.vision
    }

    override suspend fun catalog(host: HostProfile) = request(host) { binding ->
        api.catalog(binding).value().entries.map {
            CatalogTool(it.id, it.titleKo.ifBlank { it.name }, it.summaryKo, it.publisher, it.transport, it.riskTier)
        }
    }

    override suspend fun installs(host: HostProfile) = request(host) { binding ->
        api.installs(binding).value().installs.map {
            InstalledTool(it.installId, it.catalogId, it.titleKo.ifBlank { it.name }, it.enabled, it.lastTestOk, it.targetBotIds.size)
        }
    }

    override suspend fun connectors(host: HostProfile) = request(host) { binding ->
        api.connectors(binding).value().connectors.filter { entry ->
            com.agentflow.mobile.core.model.ExternalConnectorKind.entries.any { it.wire == entry.kind.trim().lowercase(java.util.Locale.ROOT) }
        }.map(DeskMappers::mapConnectorHealth)
    }

    override suspend fun tickets(host: HostProfile) = request(host) { binding ->
        api.tickets(binding).value().tickets.map { ChannelTicket(it.provider, it.expiresAt, it.consumedAt != null) }
    }

    override suspend fun channelPairings(host: HostProfile): Result<ChannelPairingsOverview> =
        request(host, write = false) { binding ->
            fun checkActiveHost() {
                val endpoint = registry.snapshot()
                if (endpoint == null ||
                    endpoint.binding !== binding ||
                    endpoint.isRevoked ||
                    (endpoint.hostId != null && endpoint.hostId != host.id) ||
                    (endpoint.pairedAtEpochMs > 0L && host.pairedAtEpochMs > 0L && endpoint.pairedAtEpochMs != host.pairedAtEpochMs) ||
                    profiles.activeProfile.value != host ||
                    sessionExpiry.isExpired(host)
                ) {
                    throw Rejected("연결된 기기가 바뀌었습니다.")
                }
            }
            checkActiveHost()
            val response = api.channelPairings(binding).value()
            checkActiveHost()
            ChannelPairingsMapper.map(response)
        }

    override suspend fun flowRuns(host: HostProfile) = request(host) { binding ->
        api.flowRuns(binding).value().workflows.map { DeskMappers.mapWorkflowRun(it) }
    }

    override suspend fun flows(host: HostProfile, bot: String) = request(host) { binding ->
        api.flows(binding, bot).value().workflows.map {
            if (it.botId != bot) throw Rejected("봇이 바뀌었습니다. 목록을 새로 고치세요.")
            com.agentflow.mobile.domain.repository.BotFlow(it.name, it.description, it.enabled)
        }
    }

    override suspend fun imageEngines(host: HostProfile) = request(host) { binding ->
        val response = api.imageEngines(binding).value()
        response.engines.map { engine ->
            ImageEngine(engine.id, listOfNotNull(engine.label, engine.defaultModel).joinToString(" · "), engine.available, response.active.engine == engine.id)
        }
    }

    override suspend fun archiveSession(host: HostProfile, session: String) = request(host, write = true) { binding ->
        api.archiveSession(binding, session).value().toSessionArchive()
    }

    private suspend fun changedSettings(binding: HostBinding, patch: JsonObject): JsonObject {
        val response = api.updateSettings(binding, patch)
        if (response.code() == 403) {
            response.errorBody()?.close()
            throw Rejected("이 기기의 권한으로는 바꿀 수 없어요. 승인·검토 권한으로 다시 연결해 주세요.")
        }
        response.value(RECHECK_TONE)
        return api.settings(binding).value(RECHECK_TONE)
    }

    override suspend fun answerTone(host: HostProfile) =
        request(host, recheck = RECHECK_TONE) { binding -> answerTone(api.settings(binding).value(RECHECK_TONE)) }

    override suspend fun changeAnswerTone(host: HostProfile, tone: AnswerTone) = request(host, write = true, recheck = RECHECK_TONE) { binding ->
        val saved = answerTone(changedSettings(binding, answerTonePatch(tone)))
        if (saved == null || saved.preset != tone.preset || (tone.preset == AnswerTonePreset.CUSTOM && saved.customText != tone.customText)) {
            throw Rejected("말투가 저장되지 않았어요. 다시 확인해 주세요.")
        }
        saved
    }

    override suspend fun limitRetry(host: HostProfile) = request(host) { binding -> limitRetry(api.settings(binding).value()) }

    override suspend fun changeLimitRetry(host: HostProfile, enabled: Boolean) = request(host, write = true) { binding ->
        val saved = limitRetry(changedSettings(binding, buildJsonObject { putJsonObject("sessions") { put("autoRetry", enabled) } }))
        if (saved != enabled) throw Rejected("한도 설정이 저장되지 않았어요. 다시 확인해 주세요.")
        enabled
    }

    override suspend fun compaction(host: HostProfile) = request(host) { binding ->
        compactionPolicy(api.settings(binding).value())
    }

    override suspend fun changeCompaction(host: HostProfile, change: CompactionChange) = request(host, write = true) { binding ->
        val saved = compactionPolicy(changedSettings(binding, compactionPatch(change)))
        val applied = when (change) {
            is CompactionChange.Auto -> saved.autoPercent == change.percent
            is CompactionChange.IdleEnabled -> saved.idle?.enabled == change.enabled
            is CompactionChange.IdlePercent -> saved.idle?.minUsedPercent == change.percent
        }
        if (!applied) throw Rejected("압축 설정이 저장되지 않았어요. 다시 확인해 주세요.")
        saved
    }

    override suspend fun edit(host: HostProfile, change: WorkspaceEdit) = request(host, write = true) { binding ->
        when (change) {
            is WorkspaceEdit.Add -> api.create(binding, buildJsonObject {
                put("name", change.name.trim())
                putJsonObject("source") { put("type", "local"); put("path", change.path.trim()) }
            }).value().project.id
            is WorkspaceEdit.Pin -> api.update(binding, change.project, buildJsonObject { put("pinned", change.pinned) }).value().id
            is WorkspaceEdit.Name -> api.update(binding, change.project, buildJsonObject { put("name", change.name.trim()) }).value().id
            is WorkspaceEdit.Defaults -> {
                val choice = change.selection
                val saved = api.update(binding, change.project, buildJsonObject {
                    put("defaultBranch", change.branch.trim().ifEmpty { null })
                    if (change.changeModel) {
                        put("defaultProvider", choice?.provider)
                        put("defaultModel", choice?.model)
                        put("defaultEffort", choice?.effort)
                    }
                }).value()
                if (change.changeModel && (saved.defaultModel != choice?.model || saved.defaultProvider != choice?.provider || saved.defaultEffort != choice?.effort)) {
                    throw Rejected("저장된 모델 설정이 선택과 다릅니다. 새 세션을 열기 전에 확인하세요.")
                }
                saved.id
            }
            is WorkspaceEdit.Vision -> api.saveVision(binding, change.project, buildJsonObject { put("vision", change.text) }).value().projectId
            is WorkspaceEdit.Git -> if (change.disconnect) api.disconnectGit(binding, change.project).value().id else api.refreshGit(binding, change.project).value().id
            is WorkspaceEdit.Start -> {
                val project = change.project
                val expectedProvider = change.provider?.trim()?.takeIf { it.isNotEmpty() } ?: project.defaultProvider
                val session = api.start(binding, newSessionBody(change)).value().session
                if (session.projectId != project.projectId || session.provider != (expectedProvider ?: session.provider) ||
                    session.model != (project.defaultModel ?: session.model) || session.effort != (project.defaultEffort ?: session.effort)
                ) throw Rejected("새 대화 설정이 요청과 다릅니다. 목록에서 확인하세요.")
                session.id
            }
            is WorkspaceEdit.Rename -> api.rename(binding, change.session, buildJsonObject { put("title", change.title.trim()) }).value().id
            is WorkspaceEdit.Archive -> {
                val result = if (change.restore) {
                    api.restoreSession(binding, change.session).explainingRestoreRefusal()
                } else {
                    api.archiveSession(binding, change.session, buildJsonObject { if (change.openTasks == OpenTasksChoice.STOP) put("workTasks", "stop") })
                        .refusingUnstoppedTasks()
                }
                result.value().session.id
            }
            is WorkspaceEdit.Account -> api.addAccount(binding, buildJsonObject {
                put("providerKind", change.provider.wire)
                put("label", change.label.trim())
                put("authMode", "subscription_cli")
                put("profileIsolation", "isolated_dir")
                put("enabled", false)
            }).value().account.id
            is WorkspaceEdit.Image -> {
                api.updateSettings(binding, buildJsonObject {
                    putJsonObject("imageGeneration") { put("engine", change.engine) }
                }).value()
                change.engine
            }
            is WorkspaceEdit.DailyAlert -> {
                val settings = api.usageSettings(binding).value()["settings"] as? JsonObject
                val budgets = settings?.get("budgets") as? JsonArray ?: throw Rejected("예산 목록을 확인할 수 없습니다.")
                val patch = dailyAlertPatch(budgets, change.limit)
                if (sessionExpiry.isExpired(host)) throw UnauthorizedSessionException()
                api.updateSettings(binding, patch).value()
                DAILY_ALERT
            }
        }
    }
}

private const val RECHECK_LIST = "목록을 새로 고치세요."
private const val RECHECK_TONE = "말투를 다시 확인해 주세요."

internal fun answerTone(settings: JsonObject): AnswerTone? {
    val style = settings["responseStyle"] as? JsonObject ?: return null
    val wire = (style["preset"] as? JsonPrimitive)?.contentOrNull
    val preset = AnswerTonePreset.entries.firstOrNull { it.wire == wire } ?: return null
    return AnswerTone(preset, (style["customText"] as? JsonPrimitive)?.contentOrNull.orEmpty())
}

internal fun answerTonePatch(tone: AnswerTone) = buildJsonObject {
    putJsonObject("responseStyle") {
        put("preset", tone.preset.wire)
        if (tone.preset == AnswerTonePreset.CUSTOM) put("customText", tone.customText)
    }
}

internal fun limitRetry(settings: JsonObject): Boolean? =
    ((settings["sessions"] as? JsonObject)?.get("autoRetry") as? JsonPrimitive)?.booleanOrNull

internal fun compactionPolicy(settings: JsonObject): CompactionPolicy {
    val compaction = settings["compaction"] as? JsonObject
    val enabled = (compaction?.get("idleCompactEnabled") as? JsonPrimitive)?.booleanOrNull
    val percent = (compaction?.get("idleCompactMinUsedPercent") as? JsonPrimitive)?.intOrNull
    val auto = compaction?.get("autoCompactThresholdPercent") ?: settings["autoCompactThresholdPercent"]
    return CompactionPolicy(
        autoPercent = (auto as? JsonPrimitive)?.intOrNull?.takeIf { it in CompactionPolicy.PERCENT_RANGE },
        idle = if (enabled != null && percent != null) IdleCompaction(enabled, percent) else null,
    )
}

internal fun compactionPatch(change: CompactionChange) = buildJsonObject {
    putJsonObject("compaction") {
        when (change) {
            is CompactionChange.Auto -> put("autoCompactThresholdPercent", change.percent)
            is CompactionChange.IdleEnabled -> put("idleCompactEnabled", change.enabled)
            is CompactionChange.IdlePercent -> put("idleCompactMinUsedPercent", change.percent)
        }
    }
}

internal fun newSessionBody(change: WorkspaceEdit.Start) = buildJsonObject {
    put("projectId", change.project.projectId)
    put("role", "agent")
    put("title", change.title.trim())
    val resolvedProvider = change.provider?.trim()?.takeIf { it.isNotEmpty() } ?: change.project.defaultProvider
    resolvedProvider?.let { put("provider", it) }
    change.accountId?.trim()?.takeIf { it.isNotEmpty() }?.let { put("accountId", it) }
    change.project.defaultModel?.let { put("model", it) }
    change.project.defaultEffort?.let { put("effort", it) }
}

private const val DAILY_ALERT = "mobile-daily-alert"

internal fun dailyAlertPatch(existing: JsonArray, amount: Double): JsonObject {
    require(amount.isFinite() && amount > 0.0)
    val alert = buildJsonObject {
        put("id", DAILY_ALERT)
        put("projectId", JsonNull)
        put("period", "daily")
        put("limitUsd", amount)
        put("warnAtPercent", 80)
        put("enabled", true)
    }
    val others = existing.filterNot { (it as? JsonObject)?.get("id") == JsonPrimitive(DAILY_ALERT) }
    return buildJsonObject { putJsonObject("usage") { put("budgets", JsonArray(others + alert)) } }
}
