package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow
import com.agentflow.mobile.core.model.VpnTransportState

interface HostConnectionRepository {
    val profiles: StateFlow<List<HostProfile>>
    val activeProfile: StateFlow<HostProfile?>
    val vpnState: StateFlow<VpnTransportState>

    suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?)
    suspend fun switchActiveHost(profileId: String): HostProfile?
    suspend fun removeProfile(profileId: String)
    suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile>
    suspend fun probeHost(baseUrl: String, bearerToken: String? = null): HostProbeResult
    suspend fun activeBearerToken(): String?
}

interface DeskSnapshotRepository {
    suspend fun fetchSnapshot(): Result<DeskSnapshot>
}

interface ApprovalRepository {
    suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome>
}

interface BotStreamRepository {
    fun observeBotStream(botId: String, runId: String? = null): Flow<AgUiStreamSignal>
}

interface EstopRepository {
    suspend fun setGlobalHalt(active: Boolean, reason: String): Result<EstopState>
}
