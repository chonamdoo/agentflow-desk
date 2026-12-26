package com.agentflow.mobile.core.network.dto

import com.agentflow.mobile.core.model.ProviderAccountCapabilities
import com.agentflow.mobile.core.model.ProviderLoginAttemptState
import com.agentflow.mobile.core.model.ProviderLoginContract
import com.agentflow.mobile.core.model.ProviderLoginInteraction
import com.agentflow.mobile.core.model.ProviderLoginSession
import com.agentflow.mobile.core.model.ProviderLoginVerificationState
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

@Serializable
data class ProviderAccountCapabilitiesDto(
    val officialLogin: Boolean = false,
    val identityVerification: Boolean = false,
    val isolatedMultiProfile: Boolean = false,
    val individualLogout: Boolean = false,
    val concurrentMultiAccount: Boolean = false,
    val perAccountUsageSource: Boolean = false,
    val latestVersionCheck: Boolean = false,
    val optInAutoUpdate: Boolean = false,
) {
    fun toDomain(): ProviderAccountCapabilities = ProviderAccountCapabilities(
        officialLogin = officialLogin,
        identityVerification = identityVerification,
        isolatedMultiProfile = isolatedMultiProfile,
        individualLogout = individualLogout,
        concurrentMultiAccount = concurrentMultiAccount,
        perAccountUsageSource = perAccountUsageSource,
        latestVersionCheck = latestVersionCheck,
        optInAutoUpdate = optInAutoUpdate,
    )
}

@Serializable
data class ProviderLoginCopyCommandResponseDto(
    val accountId: String,
    val command: String,
    val shellCommand: String? = null,
    val argv: List<String> = emptyList(),
    val envKeys: List<String> = emptyList(),
    val env: Map<String, String> = emptyMap(),
    val envRemove: List<String>? = null,
    val cwd: String,
    val profileDir: String,
)

@Serializable
data class ProviderLoginSessionResponseDto(
    val attemptId: String,
    val accountId: String,
    val state: String,
    val interaction: String,
    val expiresAt: String,
    val verificationState: String,
    val requestId: String? = null,
    val authGeneration: Long? = null,
    val deviceUserCode: String? = null,
    val reasonCode: String? = null,
    val message: String? = null,
    val deduplicated: Boolean? = null,
    val recheckRequired: Boolean? = null,
) {
    fun redactForMobile(): ProviderLoginSessionResponseDto = copy(deviceUserCode = null)

    fun toMobileDomain(): ProviderLoginSession = ProviderLoginSession(
        attemptId = attemptId,
        accountId = accountId,
        state = ProviderLoginAttemptState.fromWire(state),
        interaction = ProviderLoginInteraction.fromWire(interaction),
        expiresAt = expiresAt,
        verificationState = ProviderLoginVerificationState.fromWire(verificationState),
        requestId = requestId,
        authGeneration = authGeneration,
        reasonCode = reasonCode,
        message = message,
        deduplicated = deduplicated,
        recheckRequired = recheckRequired,
    )
}

sealed class ProviderLoginCommandRequestDto {
    data class CopyCommand(val rebind: Boolean? = null) : ProviderLoginCommandRequestDto()
    data class Start(val requestId: String, val rebind: Boolean? = null) : ProviderLoginCommandRequestDto()
    data class Status(val attemptId: String) : ProviderLoginCommandRequestDto()
    data class Cancel(val attemptId: String) : ProviderLoginCommandRequestDto()

    fun toJsonObject(): JsonObject = buildJsonObject {
        when (this@ProviderLoginCommandRequestDto) {
            is CopyCommand -> {
                rebind?.let { put("rebind", it) }
            }
            is Start -> {
                put("action", "start")
                put("requestId", requestId)
                rebind?.let { put("rebind", it) }
            }
            is Status -> {
                put("action", "status")
                put("attemptId", attemptId)
            }
            is Cancel -> {
                put("action", "cancel")
                put("attemptId", attemptId)
            }
        }
    }

    companion object {
        private val allowedFields = setOf("action", "requestId", "attemptId", "rebind")

        fun parseStrict(obj: JsonObject): ProviderLoginCommandRequestDto {
            val unknown = obj.keys - allowedFields
            require(unknown.isEmpty()) { "unknown fields: ${unknown.sorted().joinToString()}" }
            val action = readOptionalString(obj, "action")
            val requestId = readOptionalString(obj, "requestId")
            val attemptId = readOptionalString(obj, "attemptId")
            val rebind = readOptionalBoolean(obj, "rebind")
            return when (action) {
                null -> {
                    require(requestId == null && attemptId == null) {
                        "action is required when requestId or attemptId is provided"
                    }
                    CopyCommand(rebind = rebind)
                }
                "start" -> {
                    require(attemptId == null) { "attemptId is not allowed for start action" }
                    Start(
                        requestId = validateOpaqueId(requestId, "requestId"),
                        rebind = rebind,
                    )
                }
                "status" -> {
                    require(requestId == null && rebind == null) {
                        "requestId and rebind are not allowed for status action"
                    }
                    Status(attemptId = validateOpaqueId(attemptId, "attemptId"))
                }
                "cancel" -> {
                    require(requestId == null && rebind == null) {
                        "requestId and rebind are not allowed for cancel action"
                    }
                    Cancel(attemptId = validateOpaqueId(attemptId, "attemptId"))
                }
                else -> throw IllegalArgumentException("unsupported login-command action: $action")
            }
        }

        private fun readOptionalString(obj: JsonObject, field: String): String? {
            val element = obj[field] ?: return null
            val primitive = element as? JsonPrimitive
                ?: throw IllegalArgumentException("$field must be a string")
            require(primitive.isString) { "$field must be a string" }
            return primitive.content
        }

        private fun readOptionalBoolean(obj: JsonObject, field: String): Boolean? {
            val element = obj[field] ?: return null
            val primitive = element as? JsonPrimitive
                ?: throw IllegalArgumentException("$field must be a boolean")
            return primitive.booleanOrNull
                ?: throw IllegalArgumentException("$field must be a boolean")
        }

        private fun validateOpaqueId(raw: String?, field: String): String {
            val value = raw?.trim()?.takeIf { it.isNotEmpty() }
                ?: throw IllegalArgumentException("$field is required")
            require(value.length <= ProviderLoginContract.MAX_ID_LEN) {
                "$field exceeds maximum length of ${ProviderLoginContract.MAX_ID_LEN}"
            }
            require(value.all { it.isLetterOrDigit() && it.code < 128 || it in "-_.:" }) {
                "$field contains invalid characters"
            }
            return value
        }
    }
}
