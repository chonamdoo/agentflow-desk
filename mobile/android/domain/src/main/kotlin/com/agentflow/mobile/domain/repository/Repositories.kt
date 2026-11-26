package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.UsageSnapshot
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostPreview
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
    suspend fun signOutActiveDevice(): Result<Unit>
    suspend fun previewHost(baseUrl: String): HostPreview
}

enum class PairingFailureReason { TICKET_EXPIRED, NOT_ON_TAILNET, CODE_MISMATCH, OTHER }

class PairingFailedException(val reason: PairingFailureReason, message: String) : IllegalStateException(message)

class HostNotConnectedException : IllegalStateException("연결된 Desk 호스트가 없습니다")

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

interface EvidenceRepository {
    suspend fun loadEvidence(target: EvidenceTarget): Result<EvidenceDetail>
}

interface AfActionRepository {
    /** Sends the ledger's own action by index; the server derives argv from its projection. */
    suspend fun act(target: EvidenceTarget, action: AfActionRef): Result<ApprovalOutcome>
}

interface UsageRepository {
    suspend fun load(): Result<UsageSnapshot>
}

interface IncidentRepository {
    suspend fun load(): Result<IncidentOverview>
}

interface BotPromptRepository {
    /** POST /api/bots/{botId}/runs. Returns the run id only after the server acknowledged the prompt. */
    suspend fun sendBotPrompt(botId: String, prompt: String): Result<String?>
}

interface QuickInstructionRepository {
    suspend fun send(sessionId: String, text: String): Result<String>
}

interface NotificationReadStore {
    val lastReadEpochMs: StateFlow<Long>
    fun markAllRead(nowEpochMs: Long)
}
