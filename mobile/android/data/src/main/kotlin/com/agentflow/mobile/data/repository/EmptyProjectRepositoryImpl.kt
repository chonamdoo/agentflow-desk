package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.api.EmptyProjectApi
import com.agentflow.mobile.core.network.api.EmptyProjectReplyDto
import com.agentflow.mobile.core.network.api.EmptyProjectRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.EmptyProjectOutcome
import com.agentflow.mobile.domain.repository.EmptyProjectRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json

internal object EmptyProjectReplies {
    private const val UNKNOWN_REFUSAL = "컴퓨터가 요청을 받지 않았어요. 컴퓨터의 AgentFlow Desk를 확인해 주세요."

    fun outcome(status: Int, rawBody: String?, json: Json): EmptyProjectOutcome {
        val refusedByStatus = status in 400..499
        val reply = try {
            json.decodeFromString<EmptyProjectReplyDto>(rawBody.orEmpty())
        } catch (_: SerializationException) {
            return if (refusedByStatus) EmptyProjectOutcome.Refused(UNKNOWN_REFUSAL) else EmptyProjectOutcome.Unconfirmed(null)
        }
        val output = present(reply.stderr)
        val error = reply.error
        val id = present(reply.registration?.project?.id)
        return when {
            reply.timedOut == true -> EmptyProjectOutcome.Unconfirmed(output)
            error != null -> {
                val reason = refusal(error.code, error.message)
                if (status == 500) EmptyProjectOutcome.Unconfirmed(reason) else EmptyProjectOutcome.Refused(reason)
            }
            refusedByStatus -> EmptyProjectOutcome.Refused(output ?: UNKNOWN_REFUSAL)
            status !in 200..299 || reply.code == null -> EmptyProjectOutcome.Unconfirmed(output)
            reply.code != 0 -> EmptyProjectOutcome.Refused(output ?: UNKNOWN_REFUSAL)
            id == null -> EmptyProjectOutcome.Unconfirmed(output)
            else -> EmptyProjectOutcome.Created(id)
        }
    }

    fun refusal(code: String?, message: String?): String = when (code) {
        "forbidden", "mobile_readonly" ->
            "이 휴대폰에는 프로젝트를 만들 권한이 없어요. 보기 전용으로 연결했다면 컴퓨터에서 권한을 바꿔 다시 연결해 주세요."
        "project_add_restricted" ->
            "이 휴대폰은 정해진 프로젝트만 쓸 수 있어요. 새 프로젝트는 컴퓨터에서 추가해 주세요."
        else -> present(message) ?: when (code) {
            "invalid_project_name" -> "쓸 수 없는 이름이에요. 다른 이름을 적어 주세요."
            "project_folder_exists" -> "같은 이름의 폴더가 이미 있어요. 다른 이름을 적어 주세요."
            "project_folder_unavailable" -> "컴퓨터의 이 자리에 폴더를 만들 수 없어요."
            "git_not_found" -> "컴퓨터에 Git이 없어요. Git을 설치한 뒤 다시 시도해 주세요."
            "git_init_failed" -> "Git으로 새 프로젝트를 준비하지 못했어요."
            else -> UNKNOWN_REFUSAL
        }
    }

    private fun present(text: String?): String? = text?.trim()?.takeIf { it.isNotEmpty() }
}

@Singleton
class EmptyProjectRepositoryImpl @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val api: EmptyProjectApi,
    private val projects: BotParityApi,
    private val sessionExpiry: SessionExpiry,
    private val json: Json,
) : EmptyProjectRepository {
    override suspend fun create(host: HostProfile, name: String): EmptyProjectOutcome {
        val endpoint = registry.snapshot()
        if (endpoint == null || endpoint.baseUrl != host.baseUrl || profiles.activeProfile.value != host) {
            return EmptyProjectOutcome.Refused("컴퓨터와 연결이 끊겼어요. 다시 연결한 뒤 추가해 주세요.")
        }
        if (sessionExpiry.isExpired(host)) return expired()
        if (!ParityPermissionPolicy.isWritable(host.scope)) {
            return EmptyProjectOutcome.Refused(EmptyProjectReplies.refusal("mobile_readonly", null))
        }
        return try {
            val response = api.create(endpoint.binding, EmptyProjectRequestDto(name))
            if (response.code() == 401) {
                if (registry.snapshot() === endpoint && profiles.activeProfile.value == host) sessionExpiry.expire(host)
                return expired()
            }
            val rawBody = (if (response.isSuccessful) response.body() else response.errorBody())?.string()
            val outcome = EmptyProjectReplies.outcome(response.code(), rawBody, json)
            if (outcome is EmptyProjectOutcome.Created && !isListed(endpoint.binding, outcome.id)) {
                EmptyProjectOutcome.Unconfirmed("컴퓨터는 만들었다고 답했지만 프로젝트 목록에서 아직 찾지 못했어요.")
            } else {
                outcome
            }
        } catch (_: IOException) {
            EmptyProjectOutcome.Unconfirmed(null)
        }
    }

    private suspend fun isListed(binding: HostBinding, id: String): Boolean = try {
        projects.snapshot(binding).body()?.projects.orEmpty().any { it.id == id }
    } catch (_: IOException) {
        false
    } catch (_: SerializationException) {
        false
    }

    private fun expired() = EmptyProjectOutcome.Refused(UnauthorizedSessionException().message.orEmpty())
}
