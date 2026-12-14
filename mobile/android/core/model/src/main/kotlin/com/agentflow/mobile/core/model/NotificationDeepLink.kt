package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.charset.StandardCharsets

sealed interface NotificationDeepLinkTarget {
    @Immutable
    data class Approval(
        val approvalId: String,
        val cardId: String = "apr:$approvalId",
        val botId: String? = null,
        val sessionId: String? = null,
    ) : NotificationDeepLinkTarget

    @Immutable
    data class BotThread(
        val botId: String,
        val sessionId: String? = null,
    ) : NotificationDeepLinkTarget

    @Immutable
    data class ProjectSession(
        val sessionId: String,
        val projectName: String = "",
    ) : NotificationDeepLinkTarget

    @Immutable
    data class RoomThread(
        val roomId: String,
    ) : NotificationDeepLinkTarget

    @Immutable
    data class QaDetail(
        val anchor: QaResumeAnchor,
    ) : NotificationDeepLinkTarget

    data object NotificationsInbox : NotificationDeepLinkTarget
}

@Immutable
data class NotificationDeepLinkRequest(
    val target: NotificationDeepLinkTarget,
    val deliveryId: String,
    val expectedHostId: String? = null,
    val expectedEnvironmentId: String? = null,
    val expectedDeviceId: String? = null,
    val requiresBiometricUnlock: Boolean = true,
    val fromLockScreen: Boolean = false,
    val receivedAtEpochMs: Long = 0L,
)

enum class NotificationDeepLinkBlockReason(
    val titleKo: String,
    val detailKo: String,
) {
    BIOMETRIC_CANCELLED(
        titleKo = "생체 인증이 취소되었습니다",
        detailKo = "재인증을 취소해 대화 본문과 승인 행동을 열지 않았습니다. 승인이나 변경 요청은 실행되지 않았습니다.",
    ),
    BIOMETRIC_UNAVAILABLE(
        titleKo = "강한 생체 인증을 사용할 수 없습니다",
        detailKo = "이 기기에서 지문 또는 강한 생체 인증을 확인할 수 없어 잠금 알림의 대상 화면을 열지 않았습니다.",
    ),
    HOST_NOT_CONNECTED(
        titleKo = "연결된 호스트가 없습니다",
        detailKo = "페어링된 데스크톱 호스트가 없어 알림 대상을 열 수 없습니다.",
    ),
    SESSION_EXPIRED(
        titleKo = "세션 권한이 만료되었습니다",
        detailKo = "이 기기의 인증 세션이 철회되었거나 만료되어 알림 대상을 열 수 없습니다. 다시 페어링하세요.",
    ),
    CREDENTIAL_MISMATCH(
        titleKo = "다른 호스트·기기의 알림입니다",
        detailKo = "현재 연결된 호스트 또는 기기 자격과 일치하지 않아 다른 사용자·기기의 자격을 재사용하지 않고 차단했습니다.",
    ),
    DUPLICATE_DELIVERY(
        titleKo = "이미 처리된 알림입니다",
        detailKo = "중복 실행을 막기 위해 이미 처리한 알림 딥링크를 다시 열지 않았습니다.",
    ),
}

@Immutable
data class NotificationHostContext(
    val activeHostId: String? = null,
    val activeEnvironmentId: String? = null,
    val activeDeviceId: String? = null,
    val activeScope: String = MobileScope.MOBILE_READONLY.wire,
    val sessionEpoch: Long = 0L,
    val authExpired: Boolean = false,
    val reachable: Boolean = true,
    val hostHydrated: Boolean = true,
) {
    val isConnected: Boolean
        get() = !activeHostId.isNullOrBlank()

    val isReadOnly: Boolean
        get() = !MobileScope.isMobileOwner(activeScope)
}

@Immutable
data class BiometricUnlockGrant(
    val hostId: String,
    val sessionEpoch: Long,
    val deliveryId: String,
)

sealed interface NotificationDeepLinkGateState {
    data object Idle : NotificationDeepLinkGateState

    @Immutable
    data class AwaitingHostHydration(
        val request: NotificationDeepLinkRequest,
    ) : NotificationDeepLinkGateState

    @Immutable
    data class LockedPendingAuth(
        val request: NotificationDeepLinkRequest,
        val promptTitle: String,
        val promptSubtitle: String,
        val initiatedHostId: String? = null,
        val initiatedSessionEpoch: Long = 0L,
        val authGeneration: Long = 0L,
    ) : NotificationDeepLinkGateState

    @Immutable
    data class Blocked(
        val request: NotificationDeepLinkRequest,
        val reason: NotificationDeepLinkBlockReason,
        val canRetryAuth: Boolean,
        val initiatedHostId: String? = null,
        val initiatedSessionEpoch: Long = 0L,
        val authGeneration: Long = 0L,
    ) : NotificationDeepLinkGateState

    @Immutable
    data class ReadyToRoute(
        val request: NotificationDeepLinkRequest,
        val verifiedScope: String,
        val readOnlyMode: Boolean,
        val hostSessionEpoch: Long,
        val requiresOnlineVerification: Boolean,
        val verifiedHostId: String? = null,
    ) : NotificationDeepLinkGateState
}

@Immutable
data class NotificationDeepLinkMachineState(
    val gate: NotificationDeepLinkGateState = NotificationDeepLinkGateState.Idle,
    val consumedDeliveryIds: Set<String> = emptySet(),
    val activeGrant: BiometricUnlockGrant? = null,
    val authGenerationCounter: Long = 0L,
)

object NotificationDeepLinkParser {
    const val EXTRA_CARD_ID = "cardId"
    const val EXTRA_APPROVAL_ID = "approvalId"
    const val EXTRA_BOT_ID = "botId"
    const val EXTRA_SESSION_ID = "sessionId"
    const val EXTRA_PROJECT_NAME = "projectName"
    const val EXTRA_ROOM_ID = "roomId"
    const val EXTRA_HOST_ID = "hostId"
    const val EXTRA_ENVIRONMENT_ID = "environmentId"
    const val EXTRA_DEVICE_ID = "deviceId"
    const val EXTRA_DELIVERY_ID = "deliveryId"
    const val EXTRA_REQUIRES_BIOMETRIC = "requiresBiometric"
    const val EXTRA_FROM_LOCK_SCREEN = "fromLockScreen"
    const val EXTRA_TARGET_KIND = "targetKind"
    const val EXTRA_QA_AF_RUN = "afRun"
    const val EXTRA_QA_REQUEST_ID = "requestId"
    const val EXTRA_QA_ATTEMPT = "attempt"
    const val EXTRA_QA_PLATFORM = "platform"

    private const val MAX_ID_LENGTH = 256

    fun toApprovalUri(
        approvalId: String,
        cardId: String = "apr:$approvalId",
        botId: String? = null,
        sessionId: String? = null,
        hostId: String? = null,
        environmentId: String? = null,
        deviceId: String? = null,
        deliveryId: String = "apr:$approvalId",
        requiresBiometric: Boolean = true,
        fromLockScreen: Boolean = true,
    ): String = buildUri(
        host = "approval",
        params = buildList {
            add("approvalId" to approvalId)
            add("cardId" to cardId)
            botId?.takeIf { it.isNotBlank() }?.let { add("botId" to it) }
            sessionId?.takeIf { it.isNotBlank() }?.let { add("sessionId" to it) }
            appendCommonParams(this, hostId, environmentId, deviceId, deliveryId, requiresBiometric, fromLockScreen)
        },
    )

    fun toBotUri(
        botId: String,
        sessionId: String? = null,
        hostId: String? = null,
        environmentId: String? = null,
        deviceId: String? = null,
        deliveryId: String = "bot:$botId",
        requiresBiometric: Boolean = true,
        fromLockScreen: Boolean = false,
    ): String = buildUri(
        host = "bot",
        params = buildList {
            add("botId" to botId)
            sessionId?.takeIf { it.isNotBlank() }?.let { add("sessionId" to it) }
            appendCommonParams(this, hostId, environmentId, deviceId, deliveryId, requiresBiometric, fromLockScreen)
        },
    )

    fun toSessionUri(
        sessionId: String,
        projectName: String = "",
        hostId: String? = null,
        environmentId: String? = null,
        deviceId: String? = null,
        deliveryId: String = "session:$sessionId",
        requiresBiometric: Boolean = true,
        fromLockScreen: Boolean = false,
    ): String = buildUri(
        host = "session",
        params = buildList {
            add("sessionId" to sessionId)
            projectName.takeIf { it.isNotBlank() }?.let { add("projectName" to it) }
            appendCommonParams(this, hostId, environmentId, deviceId, deliveryId, requiresBiometric, fromLockScreen)
        },
    )

    fun toRoomUri(
        roomId: String,
        hostId: String? = null,
        environmentId: String? = null,
        deviceId: String? = null,
        deliveryId: String = "room:$roomId",
        requiresBiometric: Boolean = true,
        fromLockScreen: Boolean = false,
    ): String = buildUri(
        host = "room",
        params = buildList {
            add("roomId" to roomId)
            appendCommonParams(this, hostId, environmentId, deviceId, deliveryId, requiresBiometric, fromLockScreen)
        },
    )

    fun parseUri(
        rawUri: String,
        receivedAtEpochMs: Long = 0L,
    ): NotificationDeepLinkRequest? {
        val trimmed = rawUri.trim()
        if (trimmed.isEmpty()) return null
        val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
        if (!uri.scheme.equals("agentflow", ignoreCase = true)) return null
        val host = uri.host?.lowercase() ?: return null
        val params = parseQuery(uri.rawQuery.orEmpty())
        val expectedHostId = parseStrictOptionalId(params, EXTRA_HOST_ID) ?: return null
        val expectedEnvId = parseStrictOptionalId(params, EXTRA_ENVIRONMENT_ID) ?: return null
        val expectedDeviceId = parseStrictOptionalId(params, EXTRA_DEVICE_ID) ?: return null
        val fromLockScreen = parseBoolean(params[EXTRA_FROM_LOCK_SCREEN], defaultValue = false)

        return when (host) {
            "approval" -> {
                val approvalId = sanitizeRequiredId(
                    params[EXTRA_APPROVAL_ID] ?: extractApprovalIdFromCardId(params[EXTRA_CARD_ID]),
                ) ?: return null
                val cardId = sanitizeOptionalId(params[EXTRA_CARD_ID]) ?: "apr:$approvalId"
                val deliveryId = sanitizeOptionalId(params[EXTRA_DELIVERY_ID]) ?: "apr:$approvalId"
                val requiresBiometric = parseBoolean(params[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
                NotificationDeepLinkRequest(
                    target = NotificationDeepLinkTarget.Approval(
                        approvalId = approvalId,
                        cardId = cardId,
                        botId = sanitizeOptionalId(params[EXTRA_BOT_ID]),
                        sessionId = sanitizeOptionalId(params[EXTRA_SESSION_ID]),
                    ),
                    deliveryId = deliveryId,
                    expectedHostId = expectedHostId.value,
                    expectedEnvironmentId = expectedEnvId.value,
                    expectedDeviceId = expectedDeviceId.value,
                    requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                    fromLockScreen = fromLockScreen,
                    receivedAtEpochMs = receivedAtEpochMs,
                )
            }
            "bot" -> {
                val botId = sanitizeRequiredId(params[EXTRA_BOT_ID]) ?: return null
                val sessionId = sanitizeOptionalId(params[EXTRA_SESSION_ID])
                val deliveryId = sanitizeOptionalId(params[EXTRA_DELIVERY_ID]) ?: "bot:$botId:${sessionId.orEmpty()}"
                val requiresBiometric = parseBoolean(params[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
                NotificationDeepLinkRequest(
                    target = NotificationDeepLinkTarget.BotThread(botId = botId, sessionId = sessionId),
                    deliveryId = deliveryId,
                    expectedHostId = expectedHostId.value,
                    expectedEnvironmentId = expectedEnvId.value,
                    expectedDeviceId = expectedDeviceId.value,
                    requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                    fromLockScreen = fromLockScreen,
                    receivedAtEpochMs = receivedAtEpochMs,
                )
            }
            "session" -> {
                val sessionId = sanitizeRequiredId(params[EXTRA_SESSION_ID]) ?: return null
                val projectName = sanitizeDisplayLabel(params[EXTRA_PROJECT_NAME])
                val deliveryId = sanitizeOptionalId(params[EXTRA_DELIVERY_ID]) ?: "session:$sessionId"
                val requiresBiometric = parseBoolean(params[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
                NotificationDeepLinkRequest(
                    target = NotificationDeepLinkTarget.ProjectSession(sessionId = sessionId, projectName = projectName),
                    deliveryId = deliveryId,
                    expectedHostId = expectedHostId.value,
                    expectedEnvironmentId = expectedEnvId.value,
                    expectedDeviceId = expectedDeviceId.value,
                    requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                    fromLockScreen = fromLockScreen,
                    receivedAtEpochMs = receivedAtEpochMs,
                )
            }
            "room" -> {
                val roomId = sanitizeRequiredId(params[EXTRA_ROOM_ID]) ?: return null
                val deliveryId = sanitizeOptionalId(params[EXTRA_DELIVERY_ID]) ?: "room:$roomId"
                val requiresBiometric = parseBoolean(params[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
                NotificationDeepLinkRequest(
                    target = NotificationDeepLinkTarget.RoomThread(roomId = roomId),
                    deliveryId = deliveryId,
                    expectedHostId = expectedHostId.value,
                    expectedEnvironmentId = expectedEnvId.value,
                    expectedDeviceId = expectedDeviceId.value,
                    requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                    fromLockScreen = fromLockScreen,
                    receivedAtEpochMs = receivedAtEpochMs,
                )
            }
            "qa" -> {
                val parsedAnchor = QaDeepLinkParser.parse(trimmed) ?: return null
                val safeAfRun = sanitizeRequiredId(parsedAnchor.afRun) ?: return null
                val safeRequestId = sanitizeRequiredId(parsedAnchor.requestId) ?: return null
                val anchor = parsedAnchor.copy(afRun = safeAfRun, requestId = safeRequestId)
                val deliveryId = sanitizeOptionalId(params[EXTRA_DELIVERY_ID])
                    ?: "qa:${anchor.afRun}:${anchor.requestId}:${anchor.attempt ?: 0}"
                val requiresBiometric = parseBoolean(params[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
                NotificationDeepLinkRequest(
                    target = NotificationDeepLinkTarget.QaDetail(anchor),
                    deliveryId = deliveryId,
                    expectedHostId = expectedHostId.value,
                    expectedEnvironmentId = expectedEnvId.value,
                    expectedDeviceId = expectedDeviceId.value,
                    requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                    fromLockScreen = fromLockScreen,
                    receivedAtEpochMs = receivedAtEpochMs,
                )
            }
            "notifications" -> {
                val deliveryId = sanitizeOptionalId(params[EXTRA_DELIVERY_ID]) ?: "notifications:$receivedAtEpochMs"
                val requiresBiometric = parseBoolean(params[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
                NotificationDeepLinkRequest(
                    target = NotificationDeepLinkTarget.NotificationsInbox,
                    deliveryId = deliveryId,
                    expectedHostId = expectedHostId.value,
                    expectedEnvironmentId = expectedEnvId.value,
                    expectedDeviceId = expectedDeviceId.value,
                    requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                    fromLockScreen = fromLockScreen,
                    receivedAtEpochMs = receivedAtEpochMs,
                )
            }
            else -> null
        }
    }

    fun parseExtras(
        extras: Map<String, String>,
        receivedAtEpochMs: Long = 0L,
    ): NotificationDeepLinkRequest? {
        if (extras.isEmpty()) return null
        val expectedHostId = parseStrictOptionalId(extras, EXTRA_HOST_ID) ?: return null
        val expectedEnvId = parseStrictOptionalId(extras, EXTRA_ENVIRONMENT_ID) ?: return null
        val expectedDeviceId = parseStrictOptionalId(extras, EXTRA_DEVICE_ID) ?: return null
        val fromLockScreen = parseBoolean(extras[EXTRA_FROM_LOCK_SCREEN], defaultValue = false)

        if (extras[EXTRA_TARGET_KIND].equals("qa", ignoreCase = true)) {
            val afRun = sanitizeRequiredId(extras[EXTRA_QA_AF_RUN]) ?: return null
            val requestId = sanitizeRequiredId(extras[EXTRA_QA_REQUEST_ID]) ?: return null
            val attempt = extras[EXTRA_QA_ATTEMPT]?.toIntOrNull()
            val platform = QaPlatform.fromWire(extras[EXTRA_QA_PLATFORM])
            val anchor = QaResumeAnchor(
                afRun = afRun,
                requestId = requestId,
                attempt = attempt,
                platform = platform,
            )
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID])
                ?: "qa:${anchor.afRun}:${anchor.requestId}:${anchor.attempt ?: 0}"
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.QaDetail(anchor),
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        val approvalId = sanitizeRequiredId(
            extras[EXTRA_APPROVAL_ID] ?: extractApprovalIdFromCardId(extras[EXTRA_CARD_ID]),
        )
        if (approvalId != null) {
            val cardId = sanitizeOptionalId(extras[EXTRA_CARD_ID]) ?: "apr:$approvalId"
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID]) ?: cardId
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.Approval(
                    approvalId = approvalId,
                    cardId = cardId,
                    botId = sanitizeOptionalId(extras[EXTRA_BOT_ID]),
                    sessionId = sanitizeOptionalId(extras[EXTRA_SESSION_ID]),
                ),
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        val qaPayload = QaPushPayloadParser.parseFromMap(extras)
        if (qaPayload != null) {
            val parsedAnchor = qaPayload.toResumeAnchor()
            val safeAfRun = sanitizeRequiredId(parsedAnchor.afRun) ?: return null
            val safeRequestId = sanitizeRequiredId(parsedAnchor.requestId) ?: return null
            val anchor = parsedAnchor.copy(afRun = safeAfRun, requestId = safeRequestId)
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID])
                ?: "qa:${anchor.afRun}:${anchor.requestId}:${anchor.attempt ?: 0}"
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.QaDetail(anchor),
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        val roomId = sanitizeRequiredId(extras[EXTRA_ROOM_ID])
        if (roomId != null) {
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID]) ?: "room:$roomId"
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.RoomThread(roomId = roomId),
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        val botId = sanitizeRequiredId(extras[EXTRA_BOT_ID])
        if (botId != null) {
            val sessionId = sanitizeOptionalId(extras[EXTRA_SESSION_ID])
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID]) ?: "bot:$botId:${sessionId.orEmpty()}"
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.BotThread(botId = botId, sessionId = sessionId),
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        val sessionId = sanitizeRequiredId(extras[EXTRA_SESSION_ID])
        if (sessionId != null) {
            val projectName = sanitizeDisplayLabel(extras[EXTRA_PROJECT_NAME])
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID]) ?: "session:$sessionId"
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.ProjectSession(sessionId = sessionId, projectName = projectName),
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        if (extras[EXTRA_TARGET_KIND].equals("notifications", ignoreCase = true)) {
            val deliveryId = sanitizeOptionalId(extras[EXTRA_DELIVERY_ID]) ?: "notifications:$receivedAtEpochMs"
            val requiresBiometric = parseBoolean(extras[EXTRA_REQUIRES_BIOMETRIC], defaultValue = true)
            return NotificationDeepLinkRequest(
                target = NotificationDeepLinkTarget.NotificationsInbox,
                deliveryId = deliveryId,
                expectedHostId = expectedHostId.value,
                expectedEnvironmentId = expectedEnvId.value,
                expectedDeviceId = expectedDeviceId.value,
                requiresBiometricUnlock = requiresBiometric || fromLockScreen,
                fromLockScreen = fromLockScreen,
                receivedAtEpochMs = receivedAtEpochMs,
            )
        }

        return null
    }

    fun toBundleMap(request: NotificationDeepLinkRequest): Map<String, String> = buildMap {
        put(EXTRA_DELIVERY_ID, request.deliveryId)
        request.expectedHostId?.let { put(EXTRA_HOST_ID, it) }
        request.expectedEnvironmentId?.let { put(EXTRA_ENVIRONMENT_ID, it) }
        request.expectedDeviceId?.let { put(EXTRA_DEVICE_ID, it) }
        put(EXTRA_REQUIRES_BIOMETRIC, request.requiresBiometricUnlock.toString())
        put(EXTRA_FROM_LOCK_SCREEN, request.fromLockScreen.toString())
        when (val target = request.target) {
            is NotificationDeepLinkTarget.Approval -> {
                put(EXTRA_TARGET_KIND, "approval")
                put(EXTRA_APPROVAL_ID, target.approvalId)
                put(EXTRA_CARD_ID, target.cardId)
                target.botId?.let { put(EXTRA_BOT_ID, it) }
                target.sessionId?.let { put(EXTRA_SESSION_ID, it) }
            }
            is NotificationDeepLinkTarget.BotThread -> {
                put(EXTRA_TARGET_KIND, "bot")
                put(EXTRA_BOT_ID, target.botId)
                target.sessionId?.let { put(EXTRA_SESSION_ID, it) }
            }
            is NotificationDeepLinkTarget.ProjectSession -> {
                put(EXTRA_TARGET_KIND, "session")
                put(EXTRA_SESSION_ID, target.sessionId)
                if (target.projectName.isNotBlank()) put(EXTRA_PROJECT_NAME, target.projectName)
            }
            is NotificationDeepLinkTarget.RoomThread -> {
                put(EXTRA_TARGET_KIND, "room")
                put(EXTRA_ROOM_ID, target.roomId)
            }
            is NotificationDeepLinkTarget.QaDetail -> {
                put(EXTRA_TARGET_KIND, "qa")
                put(EXTRA_QA_AF_RUN, target.anchor.afRun)
                put(EXTRA_QA_REQUEST_ID, target.anchor.requestId)
                target.anchor.attempt?.let { put(EXTRA_QA_ATTEMPT, it.toString()) }
                target.anchor.platform?.let { put(EXTRA_QA_PLATFORM, it.wire) }
            }
            NotificationDeepLinkTarget.NotificationsInbox -> {
                put(EXTRA_TARGET_KIND, "notifications")
            }
        }
    }

    fun fromBundleMap(
        map: Map<String, String>,
        receivedAtEpochMs: Long = 0L,
    ): NotificationDeepLinkRequest? = parseExtras(map, receivedAtEpochMs)

    private data class OptionalIdValue(val value: String?)

    private fun parseStrictOptionalId(
        map: Map<String, String>,
        key: String,
    ): OptionalIdValue? {
        if (!map.containsKey(key)) return OptionalIdValue(null)
        val valid = sanitizeRequiredId(map[key]) ?: return null
        return OptionalIdValue(valid)
    }

    private fun extractApprovalIdFromCardId(cardId: String?): String? {
        val raw = cardId?.trim() ?: return null
        if (!raw.startsWith("apr:")) return null
        return raw.removePrefix("apr:").trim().takeIf { it.isNotEmpty() }
    }

    private fun sanitizeRequiredId(raw: String?): String? {
        val trimmed = raw?.trim() ?: return null
        if (trimmed.isEmpty() || trimmed.length > MAX_ID_LENGTH) return null
        if (trimmed.contains("..") || trimmed.contains('/') || trimmed.contains('\\')) return null
        if (trimmed.any { it.code < 0x20 || it.code == 0x7F }) return null
        return trimmed
    }

    private fun sanitizeOptionalId(raw: String?): String? = sanitizeRequiredId(raw)

    private fun sanitizeDisplayLabel(raw: String?): String {
        val trimmed = raw?.trim().orEmpty()
        if (trimmed.isEmpty() || trimmed.any { it.code < 0x20 || it.code == 0x7F }) return ""
        return trimmed.take(120)
    }

    private fun parseBoolean(raw: String?, defaultValue: Boolean): Boolean = when (raw?.trim()?.lowercase()) {
        "true", "1", "yes" -> true
        "false", "0", "no" -> false
        else -> defaultValue
    }

    private fun appendCommonParams(
        out: MutableList<Pair<String, String>>,
        hostId: String?,
        environmentId: String?,
        deviceId: String?,
        deliveryId: String,
        requiresBiometric: Boolean,
        fromLockScreen: Boolean,
    ) {
        hostId?.takeIf { it.isNotBlank() }?.let { out += EXTRA_HOST_ID to it }
        environmentId?.takeIf { it.isNotBlank() }?.let { out += EXTRA_ENVIRONMENT_ID to it }
        deviceId?.takeIf { it.isNotBlank() }?.let { out += EXTRA_DEVICE_ID to it }
        out += EXTRA_DELIVERY_ID to deliveryId
        out += EXTRA_REQUIRES_BIOMETRIC to requiresBiometric.toString()
        out += EXTRA_FROM_LOCK_SCREEN to fromLockScreen.toString()
    }

    private fun buildUri(host: String, params: List<Pair<String, String>>): String {
        val query = params.joinToString("&") { (k, v) ->
            "${encode(k)}=${encode(v)}"
        }
        return "agentflow://$host?$query"
    }

    private fun encode(value: String): String = URLEncoder.encode(value, StandardCharsets.UTF_8.name())

    private fun parseQuery(rawQuery: String): Map<String, String> {
        if (rawQuery.isBlank()) return emptyMap()
        val result = LinkedHashMap<String, String>()
        for (pair in rawQuery.split('&')) {
            if (pair.isBlank()) continue
            val idx = pair.indexOf('=')
            val key = if (idx >= 0) pair.substring(0, idx) else pair
            val value = if (idx >= 0) pair.substring(idx + 1) else ""
            val decodedKey = runCatching { URLDecoder.decode(key, StandardCharsets.UTF_8.name()) }.getOrNull() ?: continue
            val decodedValue = runCatching { URLDecoder.decode(value, StandardCharsets.UTF_8.name()) }.getOrNull() ?: continue
            if (decodedKey.isNotEmpty()) result[decodedKey] = decodedValue
        }
        return result
    }
}

object NotificationDeepLinkGateReducer {
    private const val MAX_CONSUMED_HISTORY = 128

    fun receive(
        current: NotificationDeepLinkMachineState,
        request: NotificationDeepLinkRequest,
        hostContext: NotificationHostContext,
    ): NotificationDeepLinkMachineState {
        if (request.deliveryId in current.consumedDeliveryIds) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = NotificationDeepLinkBlockReason.DUPLICATE_DELIVERY,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        if (!hostContext.hostHydrated && !hostContext.isConnected) {
            return current.copy(
                gate = NotificationDeepLinkGateState.AwaitingHostHydration(request = request),
                activeGrant = null,
            )
        }
        val block = validateHostAndSession(request, hostContext)
        if (block != null) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = block,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        val needsBiometric = requiresBiometric(request)
        if (needsBiometric) {
            val grantMatches = current.activeGrant != null &&
                current.activeGrant.hostId == hostContext.activeHostId &&
                current.activeGrant.sessionEpoch == hostContext.sessionEpoch &&
                current.activeGrant.deliveryId == request.deliveryId
            if (!grantMatches) {
                val nextGen = current.authGenerationCounter + 1L
                return current.copy(
                    gate = NotificationDeepLinkGateState.LockedPendingAuth(
                        request = request,
                        promptTitle = "지문 인증",
                        promptSubtitle = promptSubtitleFor(request.target),
                        initiatedHostId = hostContext.activeHostId,
                        initiatedSessionEpoch = hostContext.sessionEpoch,
                        authGeneration = nextGen,
                    ),
                    activeGrant = null,
                    authGenerationCounter = nextGen,
                )
            }
        }
        return current.copy(
            gate = NotificationDeepLinkGateState.ReadyToRoute(
                request = request,
                verifiedScope = hostContext.activeScope,
                readOnlyMode = hostContext.isReadOnly,
                hostSessionEpoch = hostContext.sessionEpoch,
                requiresOnlineVerification = !hostContext.reachable,
                verifiedHostId = hostContext.activeHostId,
            ),
        )
    }

    fun onBiometricResult(
        current: NotificationDeepLinkMachineState,
        succeeded: Boolean,
        biometricAvailable: Boolean,
        hostContext: NotificationHostContext,
        expectedDeliveryId: String? = null,
        expectedAuthGeneration: Long? = null,
    ): NotificationDeepLinkMachineState {
        val request: NotificationDeepLinkRequest
        val initiatedHostId: String?
        val initiatedSessionEpoch: Long
        val activeAuthGeneration: Long
        when (val gate = current.gate) {
            is NotificationDeepLinkGateState.LockedPendingAuth -> {
                request = gate.request
                initiatedHostId = gate.initiatedHostId
                initiatedSessionEpoch = gate.initiatedSessionEpoch
                activeAuthGeneration = gate.authGeneration
            }
            is NotificationDeepLinkGateState.Blocked -> {
                if (!gate.canRetryAuth) return current
                request = gate.request
                initiatedHostId = gate.initiatedHostId
                initiatedSessionEpoch = gate.initiatedSessionEpoch
                activeAuthGeneration = gate.authGeneration
            }
            else -> return current
        }
        if (expectedDeliveryId != null && request.deliveryId != expectedDeliveryId) {
            return current
        }
        if (expectedAuthGeneration != null && activeAuthGeneration != expectedAuthGeneration) {
            return current
        }
        if (request.deliveryId in current.consumedDeliveryIds) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = NotificationDeepLinkBlockReason.DUPLICATE_DELIVERY,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        if (hasHostSessionSwitched(initiatedHostId, initiatedSessionEpoch, hostContext)) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        val block = validateHostAndSession(request, hostContext)
        if (block != null) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = block,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        if (!biometricAvailable) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = NotificationDeepLinkBlockReason.BIOMETRIC_UNAVAILABLE,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        if (!succeeded) {
            val nextGen = current.authGenerationCounter + 1L
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = NotificationDeepLinkBlockReason.BIOMETRIC_CANCELLED,
                    canRetryAuth = true,
                    initiatedHostId = initiatedHostId,
                    initiatedSessionEpoch = initiatedSessionEpoch,
                    authGeneration = nextGen,
                ),
                activeGrant = null,
                authGenerationCounter = nextGen,
            )
        }
        val activeHostId = hostContext.activeHostId ?: return current.copy(
            gate = NotificationDeepLinkGateState.Blocked(
                request = request,
                reason = NotificationDeepLinkBlockReason.HOST_NOT_CONNECTED,
                canRetryAuth = false,
            ),
            activeGrant = null,
        )
        return current.copy(
            gate = NotificationDeepLinkGateState.ReadyToRoute(
                request = request,
                verifiedScope = hostContext.activeScope,
                readOnlyMode = hostContext.isReadOnly,
                hostSessionEpoch = hostContext.sessionEpoch,
                requiresOnlineVerification = !hostContext.reachable,
                verifiedHostId = activeHostId,
            ),
            activeGrant = BiometricUnlockGrant(
                hostId = activeHostId,
                sessionEpoch = hostContext.sessionEpoch,
                deliveryId = request.deliveryId,
            ),
        )
    }

    fun onRetryAuth(
        current: NotificationDeepLinkMachineState,
        hostContext: NotificationHostContext,
    ): NotificationDeepLinkMachineState {
        val gate = current.gate as? NotificationDeepLinkGateState.Blocked ?: return current
        if (!gate.canRetryAuth) return current
        if (hasHostSessionSwitched(gate.initiatedHostId, gate.initiatedSessionEpoch, hostContext)) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = gate.request,
                    reason = NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        val block = validateHostAndSession(gate.request, hostContext)
        if (block != null) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = gate.request,
                    reason = block,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        val nextGen = current.authGenerationCounter + 1L
        return current.copy(
            gate = NotificationDeepLinkGateState.LockedPendingAuth(
                request = gate.request,
                promptTitle = "지문 인증",
                promptSubtitle = promptSubtitleFor(gate.request.target),
                initiatedHostId = gate.initiatedHostId ?: hostContext.activeHostId,
                initiatedSessionEpoch = if (gate.initiatedHostId != null) gate.initiatedSessionEpoch else hostContext.sessionEpoch,
                authGeneration = nextGen,
            ),
            activeGrant = null,
            authGenerationCounter = nextGen,
        )
    }

    fun onRouteConsumed(
        current: NotificationDeepLinkMachineState,
        deliveryId: String,
    ): NotificationDeepLinkMachineState {
        val nextHistory = (current.consumedDeliveryIds + deliveryId).let { set ->
            if (set.size > MAX_CONSUMED_HISTORY) set.drop(set.size - MAX_CONSUMED_HISTORY).toSet() else set
        }
        return current.copy(
            gate = NotificationDeepLinkGateState.Idle,
            consumedDeliveryIds = nextHistory,
            activeGrant = null,
        )
    }

    fun dismiss(current: NotificationDeepLinkMachineState): NotificationDeepLinkMachineState =
        current.copy(
            gate = NotificationDeepLinkGateState.Idle,
            activeGrant = null,
        )

    fun onScreenOffOrBackground(
        current: NotificationDeepLinkMachineState,
    ): NotificationDeepLinkMachineState {
        var nextCounter = current.authGenerationCounter
        val nextGate = when (val gate = current.gate) {
            is NotificationDeepLinkGateState.ReadyToRoute -> {
                if (requiresBiometric(gate.request)) {
                    nextCounter += 1L
                    NotificationDeepLinkGateState.LockedPendingAuth(
                        request = gate.request,
                        promptTitle = "지문 인증",
                        promptSubtitle = promptSubtitleFor(gate.request.target),
                        initiatedHostId = gate.verifiedHostId,
                        initiatedSessionEpoch = gate.hostSessionEpoch,
                        authGeneration = nextCounter,
                    )
                } else {
                    gate
                }
            }
            is NotificationDeepLinkGateState.LockedPendingAuth -> {
                nextCounter += 1L
                gate.copy(authGeneration = nextCounter)
            }
            is NotificationDeepLinkGateState.Blocked -> {
                if (gate.canRetryAuth) {
                    nextCounter += 1L
                    gate.copy(authGeneration = nextCounter)
                } else {
                    gate
                }
            }
            else -> gate
        }
        return current.copy(
            gate = nextGate,
            activeGrant = null,
            authGenerationCounter = nextCounter,
        )
    }

    fun onHostOrSessionChanged(
        current: NotificationDeepLinkMachineState,
        hostContext: NotificationHostContext,
    ): NotificationDeepLinkMachineState {
        val gate = current.gate
        if (gate is NotificationDeepLinkGateState.Idle) {
            return current.copy(activeGrant = null)
        }
        if (gate is NotificationDeepLinkGateState.AwaitingHostHydration) {
            if (!hostContext.hostHydrated && !hostContext.isConnected) {
                return current
            }
            return receive(
                current = current.copy(gate = NotificationDeepLinkGateState.Idle, activeGrant = null),
                request = gate.request,
                hostContext = hostContext,
            )
        }
        val (request, initiatedHostId, initiatedSessionEpoch) = when (gate) {
            is NotificationDeepLinkGateState.LockedPendingAuth ->
                Triple(gate.request, gate.initiatedHostId, gate.initiatedSessionEpoch)
            is NotificationDeepLinkGateState.Blocked ->
                Triple(gate.request, gate.initiatedHostId, gate.initiatedSessionEpoch)
            is NotificationDeepLinkGateState.ReadyToRoute ->
                Triple(gate.request, gate.verifiedHostId, gate.hostSessionEpoch)
            else -> return current
        }
        if (gate !is NotificationDeepLinkGateState.Blocked || gate.canRetryAuth) {
            if (hasHostSessionSwitched(initiatedHostId, initiatedSessionEpoch, hostContext)) {
                return current.copy(
                    gate = NotificationDeepLinkGateState.Blocked(
                        request = request,
                        reason = NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
                        canRetryAuth = false,
                    ),
                    activeGrant = null,
                )
            }
        }
        val block = validateHostAndSession(request, hostContext)
        if (block != null) {
            return current.copy(
                gate = NotificationDeepLinkGateState.Blocked(
                    request = request,
                    reason = block,
                    canRetryAuth = false,
                ),
                activeGrant = null,
            )
        }
        val grantStillValid = current.activeGrant != null &&
            current.activeGrant.hostId == hostContext.activeHostId &&
            current.activeGrant.sessionEpoch == hostContext.sessionEpoch &&
            current.activeGrant.deliveryId == request.deliveryId
        var nextCounter = current.authGenerationCounter
        val nextGate = when (gate) {
            is NotificationDeepLinkGateState.ReadyToRoute -> {
                if (requiresBiometric(request) && !grantStillValid) {
                    nextCounter += 1L
                    NotificationDeepLinkGateState.LockedPendingAuth(
                        request = request,
                        promptTitle = "지문 인증",
                        promptSubtitle = promptSubtitleFor(request.target),
                        initiatedHostId = hostContext.activeHostId,
                        initiatedSessionEpoch = hostContext.sessionEpoch,
                        authGeneration = nextCounter,
                    )
                } else {
                    gate.copy(
                        verifiedScope = hostContext.activeScope,
                        readOnlyMode = hostContext.isReadOnly,
                        hostSessionEpoch = hostContext.sessionEpoch,
                        requiresOnlineVerification = !hostContext.reachable,
                        verifiedHostId = hostContext.activeHostId,
                    )
                }
            }
            else -> gate
        }
        return current.copy(
            gate = nextGate,
            activeGrant = if (grantStillValid) current.activeGrant else null,
            authGenerationCounter = nextCounter,
        )
    }

    private fun hasHostSessionSwitched(
        initiatedHostId: String?,
        initiatedSessionEpoch: Long,
        hostContext: NotificationHostContext,
    ): Boolean {
        if (initiatedHostId.isNullOrBlank()) return false
        if (!hostContext.isConnected) return false
        return hostContext.activeHostId != initiatedHostId ||
            hostContext.sessionEpoch != initiatedSessionEpoch
    }

    private fun requiresBiometric(request: NotificationDeepLinkRequest): Boolean =
        request.requiresBiometricUnlock ||
            request.fromLockScreen ||
            request.target is NotificationDeepLinkTarget.Approval

    private fun validateHostAndSession(
        request: NotificationDeepLinkRequest,
        hostContext: NotificationHostContext,
    ): NotificationDeepLinkBlockReason? {
        if (!hostContext.isConnected) return NotificationDeepLinkBlockReason.HOST_NOT_CONNECTED
        if (hostContext.authExpired) return NotificationDeepLinkBlockReason.SESSION_EXPIRED
        if (request.expectedHostId != null && request.expectedHostId != hostContext.activeHostId) {
            return NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH
        }
        if (request.expectedEnvironmentId != null) {
            val activeEnv = hostContext.activeEnvironmentId?.takeIf { it.isNotBlank() }
            if (activeEnv == null || activeEnv != request.expectedEnvironmentId) {
                return NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH
            }
        }
        if (request.expectedDeviceId != null) {
            val activeDevice = hostContext.activeDeviceId?.takeIf { it.isNotBlank() }
            if (activeDevice == null || activeDevice != request.expectedDeviceId) {
                return NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH
            }
        }
        return null
    }

    private fun promptSubtitleFor(target: NotificationDeepLinkTarget): String = when (target) {
        is NotificationDeepLinkTarget.Approval -> "알림의 승인 요청 열기"
        is NotificationDeepLinkTarget.BotThread -> "알림의 봇 대화 열기"
        is NotificationDeepLinkTarget.ProjectSession -> "알림의 프로젝트 대화 열기"
        is NotificationDeepLinkTarget.RoomThread -> "알림의 그룹 대화 열기"
        is NotificationDeepLinkTarget.QaDetail -> "알림의 모바일 QA 요청 열기"
        NotificationDeepLinkTarget.NotificationsInbox -> "알림함 열기"
    }
}

sealed interface NotificationEntryRoute {
    data class Approval(val approvalId: String) : NotificationEntryRoute
    data class EvidenceDetail(val runId: String) : NotificationEntryRoute
    data class ProjectSession(val sessionId: String, val projectName: String) : NotificationEntryRoute
    data class BotThread(val botId: String) : NotificationEntryRoute
}

object NotificationEntryRouteResolver {
    fun resolve(
        entry: NotificationEntry,
        snapshot: DeskSnapshot?,
    ): NotificationEntryRoute? {
        if (snapshot == null) return null
        val exactApproval = snapshot.approvals.firstOrNull { approval ->
            approval.approvalId == entry.id ||
                (approval.cardId.isNotBlank() && approval.cardId == entry.id)
        }
        if (exactApproval != null) {
            return NotificationEntryRoute.Approval(exactApproval.approvalId)
        }
        val sessionId = entry.sessionId?.takeIf { it.isNotBlank() }
        if (sessionId != null) {
            snapshot.evidence.firstOrNull { it.sessionId == sessionId }?.let {
                return NotificationEntryRoute.EvidenceDetail(it.runId)
            }
            snapshot.bots.firstOrNull { it.activeRunId == sessionId || it.botId == sessionId }?.let {
                return NotificationEntryRoute.BotThread(it.botId)
            }
            return NotificationEntryRoute.ProjectSession(sessionId = sessionId, projectName = "")
        }
        return null
    }
}
