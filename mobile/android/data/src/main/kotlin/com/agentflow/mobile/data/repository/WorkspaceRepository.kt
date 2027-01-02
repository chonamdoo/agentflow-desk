package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.FavoriteModel
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.AccountNameValidation
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderDiscoveryFormatter
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.SessionCheckpoint
import com.agentflow.mobile.core.model.SessionDerivedContext
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionPromoteGate
import com.agentflow.mobile.core.model.SessionPromoteOutcome
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionRestoreGate
import com.agentflow.mobile.core.model.SessionRestoreOutcome
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.WorkspaceApi
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.ChannelPairingsMapper
import com.agentflow.mobile.data.mapper.ConnectionsCapabilitiesMapper
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.SessionDerivedActionMapper
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.data.mapper.mapOmittedModelReasons
import com.agentflow.mobile.data.mapper.mapProviderDiscoveryInfo
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.CommandEvent
import com.agentflow.mobile.domain.repository.DeskGeneralSettings
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.QueuedSummary
import com.agentflow.mobile.domain.repository.DeliveryAction
import com.agentflow.mobile.data.mapper.DeliveryMapper
import com.agentflow.mobile.domain.repository.Workspace
import dagger.Lazy
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.domain.starter.StarterIssuesDraftPolicy
import java.io.IOException
import javax.inject.Inject
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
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
    private class Rejected(message: String?) : Exception(message)

    private suspend fun <T> request(host: HostProfile, write: Boolean = false, call: suspend (HostBinding) -> T): Result<T> {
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
        } catch (error: Rejected) {
            Result.failure(error)
        } catch (_: SerializationException) {
            Result.failure(Rejected("서버 응답을 확인할 수 없습니다. 목록을 새로 고치세요."))
        } catch (_: IOException) {
            Result.failure(Rejected("연결이 끊겼습니다. 다시 시도하기 전에 목록을 새로 고치세요."))
        }
    }

    private fun <T> Response<T>.value(): T {
        if (isSuccessful) return body() ?: throw Rejected("서버에서 결과를 받지 못했습니다.")
        val refusal = errorBody()?.use { if (code() == 403) runSuspendCatching { it.string() }.getOrNull() else null }
        if (code() == 401) throw UnauthorizedSessionException()
        throw Rejected(when (code()) {
            403 -> refusal?.let(::parseApiError)?.message ?: "이 기기에는 권한이 없습니다."
            404, 409 -> "항목이 바뀌었습니다. 목록을 새로 고치세요."
            else -> "요청을 처리하지 못했습니다 (HTTP ${code()})."
        })
    }

    private fun <T> Response<T>.unarchiveValue(): T {
        if (isSuccessful) return body() ?: throw Rejected("서버에서 결과를 받지 못했습니다.")
        if (code() == 401) throw UnauthorizedSessionException()
        throw Rejected(unarchiveFailureMessage(code(), errorBody()?.use { runSuspendCatching { it.string() }.getOrNull() }))
    }

    private fun <T> Response<T>.delivered(): T {
        if (isSuccessful) return body() ?: throw Rejected("서버에서 결과를 받지 못했습니다.")
        if (code() == 401) throw UnauthorizedSessionException()
        val raw = errorBody()?.use { runSuspendCatching { it.string() }.getOrNull() }
        throw Rejected(DeliveryMapper.refusalMessage(code(), raw))
    }

    override suspend fun codingFlows(host: HostProfile, project: String) = request(host) { binding ->
        DeliveryMapper.codingFlows(api.compositions(binding, project).delivered())
    }

    override suspend fun queuedSummary(host: HostProfile, session: String): Result<QueuedSummary> = request(host) { binding ->
        val messages = api.sessionQueue(binding, session).value().messages
        QueuedSummary(
            total = messages.size,
            held = messages.count { it.state == "held" },
        )
    }

    override suspend fun sessionGithub(host: HostProfile, sessionId: String): Result<SessionGithubLinks> =
        request(host) { binding ->
            val id = sessionId.trim()
            if (id.isEmpty() || id == "." || id == "..") return@request SessionGithubLinks()
            val response = api.sessionGithub(binding, id)
            when {
                response.isSuccessful -> SessionOverviewMapper.mapGithub(response.body())
                response.code() == 404 -> SessionGithubLinks()
                response.code() == 401 -> throw UnauthorizedSessionException()
                else -> throw java.io.IOException("이슈·PR 정보를 불러오지 못했어요 (HTTP ${response.code()}).")
            }
        }

    override suspend fun sessionDerivedContext(host: HostProfile): Result<SessionDerivedContext> = request(host) { binding ->
        SessionDerivedActionMapper.mapContext(api.snapshot(binding).value())
    }

    override suspend fun sessionCheckpoints(
        host: HostProfile,
        sessionId: String,
    ): Result<List<SessionCheckpoint>> = request(host) { binding ->
        val id = sessionId.trim()
        if (id.isEmpty() || id == "." || id == "..") throw Rejected("대화를 다시 선택하세요.")
        val response = api.checkpoints(binding, id)
        if (!response.isSuccessful) {
            if (response.code() == 401) throw UnauthorizedSessionException()
            val detail = response.errorBody()?.use { runSuspendCatching { it.string() }.getOrNull() }?.let(::parseRawApiError)
            val code = detail?.code?.takeIf { it.isNotBlank() } ?: if (response.code() == 403) "forbidden" else null
            throw Rejected(SessionRestoreGate.listErrorMessageKo(code, detail?.message))
        }
        val body = response.body() ?: throw Rejected("체크포인트 목록을 받지 못했습니다.")
        SessionDerivedActionMapper.mapCheckpoints(id, body.checkpoints)
    }

    override suspend fun restoreSessionFiles(
        host: HostProfile,
        sessionId: String,
        request: SessionRestoreRequest,
    ): Result<SessionRestoreOutcome> = request(host, write = true) { binding ->
        val id = sessionId.trim()
        if (id.isEmpty() || id == "." || id == "..") throw Rejected("대화를 다시 선택하세요.")
        if (!request.isValid) throw Rejected("체크포인트 번호 또는 답변 ID 중 하나만 지정해 주세요.")
        val body = buildJsonObject {
            request.cleanTurnId?.let { put("turnId", it) }
            request.cleanIndex?.let { put("index", it) }
            if (request.cleanPaths.isNotEmpty()) {
                put("paths", JsonArray(request.cleanPaths.map(::JsonPrimitive)))
            }
        }
        val response = api.restoreSessionFiles(binding, id, body)
        if (!response.isSuccessful) {
            if (response.code() == 401) throw UnauthorizedSessionException()
            val detail = response.errorBody()?.use { runSuspendCatching { it.string() }.getOrNull() }?.let(::parseRawApiError)
            val code = detail?.code?.takeIf { it.isNotBlank() } ?: if (response.code() == 403) "forbidden" else null
            throw Rejected(SessionRestoreGate.errorMessageKo(code, detail?.message))
        }
        val payload = response.body() ?: throw Rejected("되돌리기 결과를 받지 못했습니다.")
        SessionDerivedActionMapper.mapRestoreOutcome(payload)
    }

    override suspend fun promoteSession(
        host: HostProfile,
        sessionId: String,
        request: SessionPromoteRequest,
    ): Result<SessionPromoteOutcome> = request(host, write = true) { binding ->
        val id = sessionId.trim()
        if (id.isEmpty() || id == "." || id == "..") throw Rejected("대화를 다시 선택하세요.")
        val body = buildJsonObject {
            put("target", request.target.wire)
            request.cleanTitle?.let { put("title", it) }
            request.cleanFilename?.let { put("filename", it) }
            request.cleanProjectId?.let { put("projectId", it) }
        }
        val response = api.promoteSession(binding, id, body)
        if (!response.isSuccessful) {
            if (response.code() == 401) throw UnauthorizedSessionException()
            val detail = response.errorBody()?.use { runSuspendCatching { it.string() }.getOrNull() }?.let(::parseRawApiError)
            val code = detail?.code?.takeIf { it.isNotBlank() } ?: if (response.code() == 403) "forbidden" else null
            throw Rejected(SessionPromoteGate.errorMessageKo(code, detail?.message))
        }
        val payload = response.body() ?: throw Rejected("저장된 파일 경로를 확인하지 못했어요. 다시 시도해 주세요.")
        SessionDerivedActionMapper.mapPromoteOutcome(request.target, payload)
            ?: throw Rejected("저장된 파일 경로를 확인하지 못했어요. 다시 시도해 주세요.")
    }

    override suspend fun saveCodingFlow(
        host: HostProfile,
        project: String,
        id: String,
        yaml: String,
        expectedSha256: String?,
    ) = request(host, write = true) { binding ->
        val body = buildJsonObject {
            put("project", project)
            put("yaml", yaml)
            put("expectedSha256", expectedSha256)
        }
        api.saveComposition(binding, id, body).delivered()
        Unit
    }

    override suspend fun startCodingFlow(
        host: HostProfile,
        project: String,
        title: String,
        task: String,
        selector: String,
        requestId: String,
    ) = request(host, write = true) { binding ->
        val body = buildJsonObject {
            put("project", project)
            put("title", title)
            put("task", task)
            put("composition", selector)
            put("requestId", requestId)
        }
        DeliveryMapper.startRefusal(api.startRun(binding, body).delivered())?.let { throw Rejected(it) }
        Unit
    }

    override suspend fun pullRequests(host: HostProfile, project: String) = request(host) { binding ->
        DeliveryMapper.pullRequests(api.pullRequests(binding, project, "open").delivered())
    }

    override suspend fun pullRequest(host: HostProfile, project: String, id: String) = request(host) { binding ->
        DeliveryMapper.pullRequest(api.pullRequest(binding, id, project).delivered())
            ?: throw Rejected("PR 정보를 확인할 수 없습니다. 목록을 새로 고치세요.")
    }

    override suspend fun deliver(host: HostProfile, action: DeliveryAction) = request(host, write = true) { binding ->
        when (action) {
            is DeliveryAction.Commit ->
                api.commit(binding, action.session, buildJsonObject { put("message", action.message) }).delivered()
            is DeliveryAction.Push -> api.push(binding, action.session, buildJsonObject {}).delivered()
            is DeliveryAction.SyncPullRequests ->
                api.syncPullRequests(binding, action.project, buildJsonObject {}).delivered()
            is DeliveryAction.Merge -> api.mergePullRequest(
                binding,
                action.pullRequest,
                buildJsonObject {
                    put("method", "squash")
                    put("sha", action.headSha)
                    put("projectId", action.project)
                },
            ).delivered()
        }
        Unit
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
                        ProjectRecord.Git(status.branch, status.ahead, status.behind, status.files.map { "${it.status}  ${it.path}" }, status.truncated)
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

    override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) =
        search(host, query, project, cursor, speaker = null, includeArchived = null)

    override suspend fun search(
        host: HostProfile,
        query: String,
        project: String?,
        cursor: String?,
        speaker: String?,
        includeArchived: Boolean?,
    ) = request(host) {
        val page = api.search(it, query.trim(), project, cursor, speaker, includeArchived).value()
        WorkspacePage(page.hits.map { hit -> TranscriptHit(hit.sessionId, hit.snippet, hit.itemId) }, page.nextCursor)
    }

    override suspend fun archive(host: HostProfile, project: String, cursor: String?) = request(host) {
        val page = api.archive(it, project, cursor).value()
        WorkspacePage(page.sessions.filter { session -> session.projectId == project && !session.archivedAt.isNullOrBlank() }
            .map { session -> DeskMappers.mapProjectSession(session) }, page.nextCursor)
    }

    override suspend fun generalSettings(host: HostProfile): Result<DeskGeneralSettings> = request(host) { binding ->
        val dto = api.deskSettings(binding).value()
        DeskGeneralSettings(
            responseStylePreset = dto.responseStyle?.preset?.takeIf { it.isNotBlank() },
            responseStyleCustomText = dto.responseStyle?.customText.orEmpty(),
            autoCompactThresholdPercent = dto.compaction?.autoCompactThresholdPercent ?: dto.autoCompactThresholdPercent,
            ownerAutonomyCap = dto.autonomy?.let { it.ownerCap?.takeIf(String::isNotBlank) ?: "full" },
            unattendedAutonomyCap = dto.autonomy?.let { it.unattendedCap?.takeIf(String::isNotBlank) ?: "full" },
            defaultAutonomy = dto.autonomy?.default?.takeIf { it.isNotBlank() },
        )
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

    override suspend fun connectionsCapabilities(host: HostProfile) = request(host, write = false) { binding ->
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
        val response = api.connectionsCapabilities(binding).value()
        checkActiveHost()
        ConnectionsCapabilitiesMapper.map(response)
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

    override suspend fun flowRunSteps(host: HostProfile, runId: String) = request(host) { binding ->
        val cleanRunId = runId.trim()
        if (cleanRunId.isEmpty() || cleanRunId.contains('/') || cleanRunId.contains('\\')) {
            throw Rejected("워크플로 실행을 확인할 수 없습니다.")
        }
        DeskMappers.mapWorkflowRunSteps(api.flowRunSteps(binding, cleanRunId).value())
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

    override suspend fun setSessionPinned(host: HostProfile, sessionId: String, pinned: Boolean): Result<String?> =
        request(host, write = true) { binding ->
            val dto = api.rename(
                binding,
                sessionId,
                buildJsonObject { put("pinned", pinned) },
            ).value()
            dto.pinnedAt?.trim()?.takeIf { it.isNotEmpty() }
        }

    override suspend fun providerModelsDiscovery(host: HostProfile): Result<Map<String, ProviderDiscoveryInfo>> =
        request(host) { binding ->
            val response = api.providerModels(binding).value()
            buildMap {
                response.providers.forEach { entry ->
                    val id = entry.id.trim().lowercase()
                    if (id.isEmpty()) return@forEach
                    mapProviderDiscoveryInfo(entry.capabilities)?.let { put(id, it) }
                }
            }
        }

    override suspend fun refreshProviderModelsDetail(
        host: HostProfile,
        providerId: String,
    ): Result<ProviderDiscoveryInfo> =
        request(host, write = true) { binding ->
            val id = providerId.trim()
            if (id.isEmpty() || id == "." || id == ".." || id.contains('/') || id.contains('\\') || id.any { it.isWhitespace() || it == '\u0000' }) {
                throw Rejected("프로바이더를 확인할 수 없습니다.")
            }
            val payload = api.refreshProviderModels(binding, id).value()
            val status = payload.status.trim().lowercase()
            if (status != "live" && status != "failed") {
                throw Rejected("서버 응답을 확인할 수 없습니다. 목록을 새로 고치세요.")
            }
            ProviderDiscoveryInfo(
                status = status,
                error = payload.error?.trim()?.takeIf { it.isNotEmpty() },
                failureKind = payload.discoveryFailureKind?.trim()?.takeIf { it.isNotEmpty() },
                omittedModelCount = payload.omittedModelCount?.takeIf { it >= 0 },
                omittedModelReasons = mapOmittedModelReasons(payload.omittedModelReasons),
                fetchedAt = payload.fetchedAt?.trim()?.takeIf { it.isNotEmpty() },
            )
        }

    override suspend fun refreshProviderModels(host: HostProfile, providerId: String): Result<Unit> =
        refreshProviderModelsDetail(host, providerId).mapCatching { info ->
            if (info.status == "failed") {
                val notice = ProviderDiscoveryFormatter.resolveNotice(info)
                throw Rejected(notice.lineKo.takeIf { it.isNotBlank() } ?: info.error)
            }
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
            is WorkspaceEdit.ServiceTier -> api.rename(binding, change.session, sessionServiceTierBody(change.serviceTier)).value().id
            is WorkspaceEdit.Archive -> {
                if (change.restore) {
                    api.restoreSession(binding, change.session).unarchiveValue().session.id
                } else {
                    api.archiveSession(binding, change.session).value().session.id
                }
            }
            is WorkspaceEdit.Account -> {
                val accountName = when (val validated = AccountNameRules.validate(change.label, emptyList())) {
                    is AccountNameValidation.Invalid -> throw Rejected(validated.message)
                    is AccountNameValidation.Valid -> validated.name
                }
                api.addAccount(binding, buildJsonObject {
                    put("providerKind", change.provider.wire)
                    put("label", accountName)
                    put("displayAlias", accountName)
                    put("authMode", "subscription_cli")
                    put("profileIsolation", "isolated_dir")
                    put("enabled", false)
                }).value().account.id
            }
            is WorkspaceEdit.Image -> {
                api.updateSettings(binding, buildJsonObject {
                    putJsonObject("imageGeneration") { put("engine", change.engine) }
                }).value()
                change.engine
            }
            is WorkspaceEdit.ResponseStyle -> {
                val trimmed = change.customText
                api.updateSettings(binding, buildJsonObject {
                    putJsonObject("responseStyle") {
                        put("preset", change.preset)
                        put("customText", trimmed)
                    }
                }).value()
                val verified = api.deskSettings(binding).value().responseStyle
                if (verified?.preset != change.preset) {
                    throw Rejected("저장한 답변 말투를 서버에서 확인하지 못했습니다.")
                }
                if (change.preset == "custom" && verified.customText != trimmed) {
                    throw Rejected("저장한 직접 입력 말투를 서버에서 확인하지 못했습니다.")
                }
                change.preset
            }
            is WorkspaceEdit.AutoCompact -> {
                val pct = change.thresholdPercent
                require(pct == null || pct in 1..100) { "자동 압축 비율은 1에서 100 사이여야 합니다." }
                api.updateSettings(binding, buildJsonObject {
                    putJsonObject("compaction") {
                        if (pct == null) put("autoCompactThresholdPercent", JsonNull)
                        else put("autoCompactThresholdPercent", pct)
                    }
                }).value()
                val verifiedDto = api.deskSettings(binding).value()
                val verifiedPct = verifiedDto.compaction?.autoCompactThresholdPercent ?: verifiedDto.autoCompactThresholdPercent
                if (verifiedPct != pct) {
                    throw Rejected("저장한 자동 압축 비율을 서버에서 확인하지 못했습니다.")
                }
                pct?.toString() ?: "auto"
            }
            is WorkspaceEdit.Favorite -> {
                val stored = api.deskSettings(binding).value().models.favorites
                val next = favoriteModelsAfter(stored, change.target, change.starred)
                if (next != stored) {
                    api.updateSettings(binding, buildJsonObject {
                        putJsonObject("models") { put("favorites", JsonArray(next)) }
                    }).value()
                }
                change.target.model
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

internal fun favoriteModelOf(entry: JsonObject): FavoriteModel? {
    val provider = (entry["provider"] as? JsonPrimitive)?.contentOrNull?.trim()?.lowercase().orEmpty()
    val model = (entry["model"] as? JsonPrimitive)?.contentOrNull?.trim().orEmpty()
    return if (provider.isEmpty() || model.isEmpty()) null else FavoriteModel(provider, model)
}

internal fun favoriteModelsAfter(
    stored: List<JsonObject>,
    target: FavoriteModel,
    starred: Boolean,
): List<JsonObject> {
    val present = stored.any { favoriteModelOf(it) == target }
    return when {
        starred && !present -> stored + buildJsonObject {
            put("provider", target.provider)
            put("model", target.model)
        }
        !starred && present -> stored.filterNot { favoriteModelOf(it) == target }
        else -> stored
    }
}

internal fun unarchiveFailureMessage(httpCode: Int, rawErrorBody: String?): String {
    val detail = rawErrorBody?.let(::parseApiError)
    val errorCode = detail?.code?.trim()?.lowercase()
    val serverMessage = detail?.message?.trim()?.takeIf { it.isNotEmpty() }
    return when {
        httpCode == 409 && errorCode == "worktree_identity_mismatch" ->
            "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요."
        httpCode == 403 -> serverMessage ?: "이 기기에는 권한이 없습니다."
        httpCode == 404 -> serverMessage ?: "보관된 대화를 찾을 수 없어요. 목록을 새로 고치세요."
        httpCode == 409 -> serverMessage ?: "보관을 해제할 수 없어요. 목록을 새로 고치세요."
        else -> serverMessage ?: "보관을 해제하지 못했어요 (HTTP $httpCode)."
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
    change.serviceTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" }?.let {
        put("serviceTier", it)
    }
    val validIssue = change.issue?.takeIf { it.number > 0L && it.repo.isNotBlank() }
    val resolvedWorkKey = change.workKey?.trim()?.takeIf { it.isNotEmpty() }
        ?: validIssue?.let { "issue:${it.repo.trim()}#${it.number}" }
    resolvedWorkKey?.let { put("workKey", it) }
    validIssue?.let { issue ->
        val cleanRepo = issue.repo.trim()
        val cleanTitle = StarterIssuesDraftPolicy.sanitizePlainTitle(issue.title)
        val cleanState = issue.state.trim()
        putJsonObject("issue") {
            put("repo", cleanRepo)
            put("number", issue.number)
            if (cleanTitle.isNotEmpty()) put("title", cleanTitle)
            if (cleanState.isNotEmpty()) put("state", cleanState)
        }
    }
}

internal fun sessionServiceTierBody(serviceTier: String?) = buildJsonObject {
    val cleaned = serviceTier?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" }
    if (cleaned != null) put("serviceTier", cleaned) else put("serviceTier", JsonNull)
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
