package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SecretRequest
import com.agentflow.mobile.core.model.SecretRequestAnswer
import com.agentflow.mobile.core.model.SecretRequestStatus

interface SecretRequestRepository {
    suspend fun list(host: HostProfile, sessionId: String): Result<List<SecretRequest>>

    suspend fun answer(
        host: HostProfile,
        sessionId: String,
        requestId: String,
        answer: SecretRequestAnswer,
    ): Result<SecretRequestStatus>
}
