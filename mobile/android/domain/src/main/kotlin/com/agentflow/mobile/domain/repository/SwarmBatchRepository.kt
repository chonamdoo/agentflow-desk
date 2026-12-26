package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.SwarmBatch
import com.agentflow.mobile.core.model.SwarmBatchDecisionOutcome
import com.agentflow.mobile.core.model.SwarmSlicePatch

interface SwarmBatchRepository {
    suspend fun listBatches(
        projectId: String,
        state: String = "all",
        limit: Int = 50,
    ): Result<List<SwarmBatch>>

    suspend fun inspectBatch(
        projectId: String,
        batchId: String,
    ): Result<SwarmBatch>

    suspend fun approveBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        compositionsShown: Boolean,
    ): Result<SwarmBatchDecisionOutcome>

    suspend fun rejectBatch(
        projectId: String,
        batchId: String,
        planSha: String,
    ): Result<SwarmBatchDecisionOutcome>

    suspend fun reviseBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        baseOid: String?,
        slices: List<SwarmSlicePatch>,
    ): Result<SwarmBatch>

    suspend fun retryBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        sliceRefs: List<String>? = null,
    ): Result<SwarmBatchDecisionOutcome>
}
