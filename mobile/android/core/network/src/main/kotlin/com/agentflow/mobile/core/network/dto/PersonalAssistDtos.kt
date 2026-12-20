package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

@Serializable
data class DevicePresenceRequestDto(
    val deviceId: String? = null,
    val online: Boolean,
    val supportedKinds: List<String> = emptyList(),
    val ttlSecs: Long? = null,
)

@Serializable
data class DevicePresenceResponseDto(
    val deviceId: String = "",
    val online: Boolean = false,
    val supportedKinds: List<String> = emptyList(),
)

@Serializable
data class PendingDeviceQueryDto(
    val requestId: String,
    val deviceId: String,
    val botId: String,
    val conversationId: String,
    val queryKind: String,
    val scope: JsonObject,
    val expiresAt: String,
    val permissionVersion: Long,
)

@Serializable
data class PendingDeviceQueriesResponseDto(
    val deviceId: String = "",
    val requests: List<PendingDeviceQueryDto> = emptyList(),
)

@Serializable
data class DeviceRespondRequestDto(
    val requestId: String,
    val deviceId: String,
    val permissionVersion: Long,
    val decision: String,
    val payload: JsonObject? = null,
)

@Serializable
data class DeviceRespondResponseDto(
    val recorded: Boolean = false,
    val requestId: String = "",
    val status: String = "",
)

@Serializable
data class PersonalActionSummaryDto(
    val actionId: String,
    val approvalId: String? = null,
    val owner: String = "",
    val deviceScope: String = "",
    val botId: String = "",
    val conversationId: String = "",
    val connectionId: String = "",
    val connectorId: String = "",
    val serviceKind: String = "",
    val accountId: String = "",
    val actionKind: String = "",
    val state: String = "",
    val canonicalPayloadSha256: String = "",
    val effectFingerprint: String = "",
    val effectId: String = "",
    val permissionVersion: Long = 0L,
    val policyEpoch: Long = 0L,
    val expiresAt: Long = 0L,
    val confirmRepeat: Boolean = false,
    val targetRef: String = "",
    val preview: JsonElement? = null,
    val approvedAt: Long? = null,
    val approvedBy: String? = null,
    val approvedDevice: String? = null,
    val claimedAt: Long? = null,
    val dispatchAttemptedAt: Long? = null,
    val completedAt: Long? = null,
    val outcomeCode: String? = null,
    val externalRef: String? = null,
    val createdAt: Long = 0L,
    val updatedAt: Long = 0L,
)

@Serializable
data class PersonalActionsListResponseDto(
    val actions: List<PersonalActionSummaryDto> = emptyList(),
)

@Serializable
data class PersonalActionDetailResponseDto(
    val action: PersonalActionSummaryDto,
)

@Serializable
data class PersonalActionBoundDecisionRequestDto(
    val approvalId: String,
    val canonicalPayloadSha256: String,
    val permissionVersion: Long,
    val effectId: String,
)

@Serializable
data class PersonalActionApproveResponseDto(
    val approved: Boolean = false,
    val action: PersonalActionSummaryDto,
)

@Serializable
data class PersonalActionRejectRequestDto(
    val reason: String? = null,
)

@Serializable
data class PersonalActionRejectResponseDto(
    val rejected: Boolean = false,
    val action: PersonalActionSummaryDto,
)

@Serializable
data class PersonalActionExecuteResponseDto(
    val ok: Boolean = false,
    val state: String = "",
    val actionId: String = "",
    val effectId: String = "",
    val externalRef: String? = null,
    val outcomeCode: String? = null,
    val reconcileRequired: Boolean = false,
    val action: PersonalActionSummaryDto? = null,
)

@Serializable
data class PersonalActionReconcileRequestDto(
    val providerResultId: String? = null,
)

@Serializable
data class PersonalWebHandoffSessionStatusDto(
    val ok: Boolean = false,
    val webSessionId: String = "",
    val botId: String = "",
    val siteId: String = "",
    val origin: String = "",
    val accountId: String = "",
    val persistenceMode: String = "",
    val status: String = "",
    val expiresAtMs: Long? = null,
    val version: Long = 0L,
    val observedAt: String = "",
)
