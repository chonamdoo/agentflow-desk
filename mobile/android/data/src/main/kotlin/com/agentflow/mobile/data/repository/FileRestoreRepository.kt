package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.api.CheckpointDto
import com.agentflow.mobile.core.network.api.FileRestoreApi
import com.agentflow.mobile.core.network.api.RestoreDetailDto
import com.agentflow.mobile.core.network.api.restoreBeforeTurn
import com.agentflow.mobile.core.network.dto.ApiErrorEnvelopeDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.FileRestore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.RestoreBlock
import com.agentflow.mobile.domain.repository.RestorePoint
import com.agentflow.mobile.domain.repository.RestoreResult
import com.agentflow.mobile.domain.repository.RestoreTimeline
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import retrofit2.Response

private const val RESTORABLE_ROLE = "agent"
private const val HTTP_UNAUTHORIZED = 401
private const val FIRST_SERVER_FAULT = 500
private const val CHECK_CONNECTION = "연결을 확인하고 다시 시도해 주세요."
private const val NO_GIT = "Git으로 관리하는 폴더에서 한 대화만 파일을 되돌릴 수 있어요."
private const val FOLDER_LOST = "이 대화의 작업 폴더를 쓸 수 없어 되돌리지 않았어요."
private val BUSY_STATUSES = setOf("running", "waiting")
private val NOT_STARTED_CODES = setOf("shutting_down")
private val WHITESPACE = Regex("\\s+")
private val restoreErrorJson = Json { ignoreUnknownKeys = true }

private val RESTORE_REASONS = mapOf(
    "turn_running" to "답변이 진행 중이라 되돌리지 않았어요. 끝나거나 멈춘 뒤에 다시 눌러 주세요.",
    "session_archived" to "보관한 대화라 되돌리지 않았어요.",
    "session_read_only" to "읽기만 하는 대화라 파일을 되돌릴 수 없어요.",
    "worktree_removed" to "이 대화의 작업 폴더가 지워져 되돌릴 수 없어요.",
    "worktree_retiring" to "작업 폴더를 정리하는 중이라 되돌리지 않았어요.",
    "af_worktree_forbidden" to FOLDER_LOST,
    "worktree_binding_mismatch" to FOLDER_LOST,
    "workspace_lease_timeout" to "다른 일이 같은 폴더를 쓰고 있어 되돌리지 않았어요. 잠시 뒤에 다시 눌러 주세요.",
    "restore_failed" to "되돌리다가 멈췄어요. 일부 파일이 이미 바뀌었을 수 있으니 컴퓨터에서 확인해 주세요.",
    "checkpoint_not_found" to "그 시점의 기록을 찾지 못해 되돌리지 않았어요.",
    "no_baseline" to "그 답변보다 앞선 기록이 없어 되돌리지 않았어요.",
    "not_a_git_repo" to NO_GIT,
    "af_session_unsupported" to NO_GIT,
    "everyday_session_no_git" to NO_GIT,
)

private fun JsonObject.text(key: String) = (get(key) as? JsonPrimitive)?.contentOrNull

private fun SessionItemDto.userText(): String? {
    val body = item as? JsonObject ?: return null
    if (body.text("kind") != "user_message") return null
    return ((body["input"] as? JsonObject)?.text("text") ?: body.text("text")).orEmpty()
}

private fun headline(text: String) =
    text.lineSequence().map { it.trim().replace(WHITESPACE, " ") }.firstOrNull { it.isNotEmpty() }.orEmpty()

internal fun restoreTimeline(detail: RestoreDetailDto, checkpoints: List<CheckpointDto>): RestoreTimeline {
    val firstWords = detail.items.sortedBy { it.position }
        .mapNotNull { item -> item.userText()?.let { text -> item to text } }
        .distinctBy { (item, _) -> item.turnId }
        .associateBy { (item, _) -> item.turnId }
    val points = checkpoints.sortedBy { it.index }.distinctBy { it.turnId }.drop(1).mapNotNull { checkpoint ->
        val turn = checkpoint.turnId?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
        val started = firstWords[turn]
        RestorePoint(
            turnId = turn,
            title = headline(started?.second.orEmpty()),
            atEpochMs = DeskMappers.parseInstantMs(started?.first?.createdAt ?: checkpoint.createdAt),
        )
    }
    val session = detail.session
    val block = when {
        !session.role.equals(RESTORABLE_ROLE, ignoreCase = true) || session.afRun != null -> RestoreBlock.NOT_AVAILABLE
        session.archivedAt != null -> RestoreBlock.ARCHIVED
        session.worktreeRemovedAt != null -> RestoreBlock.FOLDER_REMOVED
        session.status in BUSY_STATUSES -> RestoreBlock.BUSY
        points.isNotEmpty() -> null
        checkpoints.isEmpty() && firstWords.isNotEmpty() -> RestoreBlock.NOT_AVAILABLE
        else -> RestoreBlock.NO_ANSWER_YET
    }
    return RestoreTimeline(points.reversed(), block)
}

class FileRestoreRepository @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val api: FileRestoreApi,
    private val sessionExpiry: SessionExpiry,
) : FileRestore {
    private class Refused(message: String) : Exception(message)

    private fun endpointOf(host: HostProfile): ActiveHostEndpoint? = registry.snapshot()?.takeIf {
        it.baseUrl == host.baseUrl && it.hostId == host.id && it.pairedAtEpochMs == host.pairedAtEpochMs &&
            profiles.activeProfile.value == host
    }

    private fun refusal(response: Response<*>): Pair<String?, String> {
        val error = runCatching {
            restoreErrorJson.decodeFromString<ApiErrorEnvelopeDto>(response.errorBody()?.string().orEmpty()).error
        }.getOrNull()
        val reason = RESTORE_REASONS[error?.code]
            ?: serverErrorMessageKo(error?.code, error?.message)
            ?: "요청을 처리하지 못했어요 (HTTP ${response.code()})."
        return error?.code to reason
    }

    private fun expire(host: HostProfile, endpoint: ActiveHostEndpoint): UnauthorizedSessionException {
        if (registry.snapshot() === endpoint && profiles.activeProfile.value == host) sessionExpiry.expire(host)
        return UnauthorizedSessionException()
    }

    private fun <T> Response<T>.read(): T {
        if (code() == HTTP_UNAUTHORIZED) throw UnauthorizedSessionException()
        if (!isSuccessful) throw Refused(refusal(this).second)
        return body() ?: throw SerializationException("empty response")
    }

    override suspend fun timeline(host: HostProfile, session: String): Result<RestoreTimeline> {
        val endpoint = endpointOf(host) ?: return Result.failure(Refused(CHECK_CONNECTION))
        if (sessionExpiry.isExpired(host)) return Result.failure(UnauthorizedSessionException())
        return try {
            val timeline = coroutineScope {
                val checkpoints = async { api.checkpoints(endpoint.binding, session).read().checkpoints }
                val detail = async { api.detail(endpoint.binding, session).read() }
                restoreTimeline(detail.await(), checkpoints.await())
            }
            if (endpointOf(host) !== endpoint) throw Refused("연결된 컴퓨터가 바뀌었어요. 다시 열어 주세요.")
            Result.success(timeline)
        } catch (_: UnauthorizedSessionException) {
            Result.failure(expire(host, endpoint))
        } catch (error: Refused) {
            Result.failure(error)
        } catch (_: SerializationException) {
            Result.failure(Refused("서버 응답을 읽지 못했어요. 다시 시도해 주세요."))
        } catch (_: IOException) {
            Result.failure(Refused("연결이 끊겨 시점을 불러오지 못했어요. 다시 시도해 주세요."))
        }
    }

    override suspend fun restore(host: HostProfile, session: String, turnId: String): RestoreResult {
        val endpoint = endpointOf(host) ?: return RestoreResult.Refused(CHECK_CONNECTION)
        if (sessionExpiry.isExpired(host)) return RestoreResult.Refused(UnauthorizedSessionException().message.orEmpty())
        return try {
            val response = api.restore(endpoint.binding, session, restoreBeforeTurn(turnId))
            val files = response.body()
            when {
                response.code() == HTTP_UNAUTHORIZED -> RestoreResult.Refused(expire(host, endpoint).message.orEmpty())
                !response.isSuccessful -> {
                    val (code, reason) = refusal(response)
                    if (response.code() >= FIRST_SERVER_FAULT && code !in NOT_STARTED_CODES) RestoreResult.Unknown
                    else RestoreResult.Refused(reason)
                }
                files == null -> RestoreResult.Unknown
                else -> RestoreResult.Done(files.restored.size, files.deleted.size)
            }
        } catch (_: SerializationException) {
            RestoreResult.Unknown
        } catch (error: IOException) {
            if (error.message == DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE) RestoreResult.Refused(CHECK_CONNECTION)
            else RestoreResult.Unknown
        }
    }
}
