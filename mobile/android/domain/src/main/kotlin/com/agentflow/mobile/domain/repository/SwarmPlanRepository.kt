package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SwarmPlan
import com.agentflow.mobile.core.model.SwarmPlanOutcome
import com.agentflow.mobile.core.model.SwarmPlanSliceEdit

interface SwarmPlanRepository {
    suspend fun plans(host: HostProfile, projectId: String): Result<List<SwarmPlan>>

    suspend fun approve(host: HostProfile, projectId: String, plan: SwarmPlan, compositionsShown: Boolean): Result<SwarmPlanOutcome>

    suspend fun reject(host: HostProfile, projectId: String, plan: SwarmPlan): Result<SwarmPlanOutcome>

    suspend fun retry(host: HostProfile, projectId: String, plan: SwarmPlan, sliceRef: String): Result<SwarmPlanOutcome>

    suspend fun revise(host: HostProfile, projectId: String, plan: SwarmPlan, edits: List<SwarmPlanSliceEdit>): Result<Unit>
}
