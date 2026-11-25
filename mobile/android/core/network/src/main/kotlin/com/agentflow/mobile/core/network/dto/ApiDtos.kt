package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class HealthResponseDto(
    val ok: Boolean = false,
    val name: String = "",
    val version: String = "",
    val uptimeSec: Double = 0.0,
)

@Serializable
data class EnvironmentInfoDto(
    val schema: Int = 1,
    val environmentId: String = "",
    val serverVersion: String = "",
    val tailscaleIngress: Boolean = false,
)

@Serializable
data class AuthStatusDto(
    val remote: Boolean = false,
    val signedIn: Boolean = false,
    val networkEnabled: Boolean = false,
)

@Serializable
data class PairExchangeRequestDto(
    val code: String,
    val deviceLabel: String,
    val env: String,
)

@Serializable
data class PairExchangeResponseDto(
    val sessionId: String,
    val sessionToken: String,
    val scope: String = "mobile:standard",
    val boundHost: String = "",
    val expiresAt: String = "",
    val hostId: String = "",
    val serverVersion: String = "",
)

@Serializable
data class BotDto(
    val botId: String,
    val slug: String = "",
    val displayName: String = "",
    val role: String = "",
    val policyEpoch: Int = 1,
    val state: String = "IDLE",
    val avatarSeed: String? = null,
)

@Serializable
data class BotsListResponseDto(
    val bots: List<BotDto> = emptyList(),
)

@Serializable
data class BotsStatusDto(
    val estop: Boolean = false,
    val estopEpoch: Int = 0,
    val policyEpoch: Int = 1,
    val guaranteeGrade: String = "D · seatbelt",
)

@Serializable
data class BotApprovalDto(
    val approvalId: String,
    val cardId: String = "",
    val botId: String = "",
    val botName: String = "",
    val runId: String = "",
    val actionId: String = "",
    val actionClass: String = "write_external",
    val reversible: Boolean = true,
    val tainted: Boolean = false,
    val payloadSha256: String = "",
    val policyEpoch: Int = 1,
    val status: String = "pending",
    val createdAt: String = "",
    val expiresAtMs: Long = 0L,
)

@Serializable
data class NeedsYouDescriptorDto(
    val tool: String = "",
    val actionClass: String = "write_external",
    val target: String = "",
)

@Serializable
data class NeedsYouCardDto(
    val cardId: String = "",
    val approvalId: String = "",
    val botId: String = "",
    val botName: String = "",
    val runId: String = "",
    val descriptor: NeedsYouDescriptorDto? = null,
    val payloadSha256: String = "",
    val policyEpoch: Int = 1,
)

@Serializable
data class BotApprovalsResponseDto(
    val estop: Boolean = false,
    val approvals: List<BotApprovalDto> = emptyList(),
    val cards: List<NeedsYouCardDto> = emptyList(),
)

@Serializable
data class IssueBotTicketRequestDto(
    val approvalId: String,
    val cardId: String? = null,
    val action: String,
    val payloadSha256: String,
    val policyEpoch: Int,
    val biometricVerified: Boolean = false,
)

@Serializable
data class ApiErrorDetailDto(
    val code: String? = null,
    val message: String? = null,
)

@Serializable
data class ApiErrorEnvelopeDto(
    val error: ApiErrorDetailDto? = null,
)

@Serializable
data class SignedActionTicketDto(
    val ticketId: String,
    val cardId: String,
    val approvalId: String,
    val action: String,
    val payloadSha256: String,
    val botId: String,
    val policyEpoch: Int,
    val channel: String,
    val deviceBinding: String,
    val exp: Long,
    val nonce: String,
    val mac: String,
)

@Serializable
data class IssueBotTicketResponseDto(
    val ticket: SignedActionTicketDto? = null,
)

@Serializable
data class SignedTicketDispatchRequestDto(
    val kind: String = "ticket",
    val ticket: SignedActionTicketDto,
)

@Serializable
data class TicketDispatchResponseDto(
    val dispatched: Boolean = false,
    val ok: Boolean = false,
    val code: String? = null,
    val message: String? = null,
)

@Serializable
data class EstopRequestDto(
    val active: Boolean,
    val reason: String,
)

@Serializable
data class EstopResponseDto(
    val estop: Boolean = false,
    val estopEpoch: Int = 0,
)

@Serializable
data class ProjectDto(
    val id: String,
    val name: String = "",
    val path: String = "",
    val defaultBranch: String = "main",
)

@Serializable
data class SessionDto(
    val id: String,
    val projectId: String = "",
    val title: String = "",
    val status: String = "idle",
)

@Serializable
data class InboxItemDto(
    val id: String,
    val kind: String = "approval",
    val status: String = "open",
    val title: String = "",
    val body: String = "",
    val projectId: String? = null,
    val sessionId: String? = null,
)

@Serializable
data class SnapshotResponseDto(
    val seq: Long = 0L,
    val serverVersion: String = "",
    val generatedAt: String = "",
    val projects: List<ProjectDto> = emptyList(),
    val sessions: List<SessionDto> = emptyList(),
    val inbox: List<InboxItemDto> = emptyList(),
)

@Serializable
data class ResolveInboxRequestDto(
    val status: String = "resolved",
    val note: String? = null,
)

@Serializable
data class AfOperationRequestDto(
    val mode: String? = null,
    val project: String? = null,
    val run: String? = null,
)

@Serializable
data class AfOperationResponseDto(
    val code: Int = 0,
    val stdout: String = "",
    val stderr: String = "",
    val timedOut: Boolean = false,
)
