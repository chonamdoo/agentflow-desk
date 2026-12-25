package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ReviewPolicyDraft
import com.agentflow.mobile.core.network.api.ReviewConfigApi
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.ParallelReviewMapper
import com.agentflow.mobile.data.mapper.ReviewConfigMapper
import com.agentflow.mobile.data.mapper.mapProviderDirectory
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ReviewConfigContext
import com.agentflow.mobile.domain.repository.ReviewConfigOverview
import com.agentflow.mobile.domain.repository.ReviewConfigRepository
import com.agentflow.mobile.domain.repository.ReviewProjectOption
import com.agentflow.mobile.domain.repository.ReviewSaveOutcome
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import retrofit2.Response

class ReviewConfigRepositoryImpl @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val api: ReviewConfigApi,
    private val sessionExpiry: SessionExpiry,
    private val json: Json,
) : ReviewConfigRepository {
    private class Rejected(message: String) : Exception(message)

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
        } catch (error: CancellationException) {
            throw error
        } catch (error: UnauthorizedSessionException) {
            if (registry.snapshot() === endpoint && profiles.activeProfile.value == host) sessionExpiry.expire(host)
            Result.failure(error)
        } catch (error: Rejected) {
            Result.failure(error)
        } catch (_: SerializationException) {
            Result.failure(Rejected("서버 응답을 확인할 수 없습니다. 다시 불러오세요."))
        } catch (_: IOException) {
            Result.failure(Rejected("연결이 끊겼습니다. 다시 불러오세요."))
        }
    }

    private fun <T> Response<T>.value(): T {
        if (isSuccessful) return body() ?: throw Rejected("서버에서 결과를 받지 못했습니다.")
        if (code() == 401) throw UnauthorizedSessionException()
        val error = ReviewConfigMapper.parseError(code(), errorBody()?.string(), json)
        throw Rejected("리뷰 설정을 불러오지 못했습니다: ${error.detail.ifBlank { error.code }} (${error.code})")
    }

    override suspend fun overview(host: HostProfile) = request(host) { binding ->
        val snapshot = api.snapshot(binding).value()
        val capabilities = snapshot.capabilities
        val entry = capabilities?.takeIf { it.schema == 1 }?.items?.get(ParallelReviewMapper.PARALLEL_REVIEW_CAPABILITY_ID)
        ReviewConfigOverview(
            capabilityAvailable = ParallelReviewMapper.isParallelReviewAvailable(capabilities),
            capabilityReason = when {
                capabilities == null -> "absent"
                capabilities.schema != 1 -> "schema_unsupported"
                entry == null -> "absent"
                else -> entry.reason?.trim()?.takeIf { it.isNotEmpty() }
            },
            projects = snapshot.projects.filter { it.archivedAt.isNullOrBlank() }
                .map { ReviewProjectOption(it.id, it.name?.trim()?.takeIf { name -> name.isNotEmpty() } ?: it.path.ifBlank { it.id }) },
            attempts = ReviewConfigMapper.attemptsByProject(snapshot),
            providers = mapProviderDirectory(snapshot.providers),
        )
    }

    override suspend fun load(host: HostProfile, projectId: String, refresh: Boolean) = request(host) { binding ->
        val status = ReviewConfigMapper.parseStatus(api.status(binding, projectId, if (refresh) 1 else null).value(), projectId)
        if (status.projectId != projectId) throw Rejected("프로젝트가 바뀌었습니다. 다시 불러오세요.")
        val accounts = optional { api.accounts(binding) }?.let(ReviewConfigMapper::parseAccounts)
        val windows = optional { api.limits(binding) }?.windows?.let(ReviewConfigMapper::mapWindows).orEmpty()
        ReviewConfigContext(status, accounts?.first.orEmpty(), windows + accounts?.second.orEmpty())
    }

    private suspend fun <T> optional(call: suspend () -> Response<T>): T? = try {
        call().takeIf { it.isSuccessful }?.body()
    } catch (error: CancellationException) {
        throw error
    } catch (_: IOException) {
        null
    } catch (_: SerializationException) {
        null
    }

    override suspend fun save(host: HostProfile, projectId: String, draft: ReviewPolicyDraft) = request(host, write = true) { binding ->
        val response = api.update(binding, ReviewConfigMapper.buildUpdateRequest(projectId, draft))
        when {
            response.isSuccessful -> {
                val body = response.body() ?: throw Rejected("서버에서 결과를 받지 못했습니다.")
                if ((body["ok"] as? JsonPrimitive)?.booleanOrNull != true) throw Rejected("저장 결과를 확인할 수 없습니다. 다시 불러오세요.")
                val status = body["status"] as? JsonObject ?: throw Rejected("저장 결과를 확인할 수 없습니다. 다시 불러오세요.")
                ReviewSaveOutcome.Saved(ReviewConfigMapper.parseStatus(status, projectId))
            }
            response.code() == 401 -> throw UnauthorizedSessionException()
            else -> ReviewSaveOutcome.Rejected(ReviewConfigMapper.parseError(response.code(), response.errorBody()?.string(), json))
        }
    }
}
