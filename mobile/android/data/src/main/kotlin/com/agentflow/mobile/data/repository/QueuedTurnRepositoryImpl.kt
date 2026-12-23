package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.network.api.QueuedTurnApi
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.QueuedTurnRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.serialization.json.Json

@Singleton
class QueuedTurnRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: QueuedTurnApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : QueuedTurnRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun sendNow(host: HostProfile, sessionId: String, queueId: String): Result<Unit> =
        guard.execute(host, write = true) { binding ->
            guard.unwrap(api.sendNow(binding, sessionId, queueId), "말을 보내지 못했습니다")
            Unit
        }

    override suspend fun delete(host: HostProfile, sessionId: String, queueId: String): Result<Unit> =
        guard.execute(host, write = true) { binding ->
            guard.unwrap(api.delete(binding, sessionId, queueId), "말을 지우지 못했습니다")
            Unit
        }
}
