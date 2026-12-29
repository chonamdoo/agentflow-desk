package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.ChannelCapabilityDescriptor
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalBotsCapabilities
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.McpConnectionsCapabilities
import java.util.Locale

internal enum class ConnectionTab(val label: String, val testTag: String) {
    TOOLS("도구", "connections-tab-tools"),
    CHANNELS("채널", "connections-tab-channels"),
    EXTERNAL_BOTS("외부 봇", "connections-tab-external-bots"),
}

internal object ConnectionsCopy {
    const val SCREEN_TITLE = "연결"
    const val DESKTOP_ONLY_NOTICE = "새 연결과 자격 증명 설정은 Mac에서 할 수 있어요"
    const val DESKTOP_ONLY_ACTION_HINT = "이 기기에서는 상태 확인과 발송 승인·보류만 할 수 있어요. 새 연결과 연결 해제는 Mac에서 할 수 있어요."
    const val MCP_ALL_PERMITTED_BOTS = "모든 허용된 봇"
    const val MCP_SELECTED_BOTS_PREFIX = "선택한 봇만"
    const val GMAIL_CAPABILITY = "읽기 · 검색 · 승인 후 답장 발송"
    const val GMAIL_UNCONNECTED_CAPABILITY = "읽기 · 검색 · 연결 후 발송 권한 확인"
    const val GMAIL_READ_ONLY_CAPABILITY = "읽기 · 검색 전용 · 발송 권한 없음"
    const val IMAP_CAPABILITY = "읽기 전용 · SMTP 발송 미지원"
    const val THREADS_CAPABILITY = "수신 · 승인 후 게시"
    const val THREADS_UNCONNECTED_CAPABILITY = "수신 · 연결 후 게시 권한 확인"
    const val THREADS_READ_ONLY_CAPABILITY = "수신 전용 · 게시 권한 없음"
    const val MESSENGER_CAPABILITY = "수신 · 승인 후 발송"
    const val MESSENGER_AUTO_RECEIVE_CAPABILITY = "수신 · 자동 수신 · 승인 후 발송"
    const val SOCIAL_DRAFT_CAPABILITY = "초안 · 승인 후 게시"
    const val SOCIAL_SEND_CAPABILITY = "승인 후 게시"
    const val CHANNEL_CAPABILITY_UNVERIFIED = "기능 정보 확인 필요 · 발송 승인 잠김"
    const val CHANNEL_CAPABILITY_READ_ONLY_FALLBACK = "읽기 전용 · 발송 미지원"
    const val CHANNEL_CAPABILITY_DRAFT_ONLY_FALLBACK = "초안 전용 · 발송 미지원"
    const val EXPIRED_CHANNEL_STATUS = "다시 로그인 필요"
    const val EXPIRED_CHANNEL_PRESERVED = "기존 봇과 방 설정은 유지돼요"
    const val EXTERNAL_BOT_CAPABILITY = "읽기 전용 · 도구 실행 꺼짐"
    const val EXTERNAL_BOT_POLICY_BODY = "외부 봇은 허용된 대화방의 메시지만 읽고 답장해요. 도구 실행과 파일 변경은 꺼져 있어요."
    const val EXTERNAL_BOT_DESKTOP_ONLY_BODY = "외부 봇 연결·해제는 데스크톱(웹·Mac)에서 할 수 있어요."
    const val EXTERNAL_BOT_EMPTY_TITLE = "외부 봇 목록은 데스크톱에서 확인해요"
    const val EXTERNAL_BOT_EMPTY_BODY = "연결된 외부 봇 목록과 연결·해제는 데스크톱(웹·Mac)에서 확인할 수 있어요."
    const val EXTERNAL_BOT_CATALOG_SECTION = "외부 봇 카탈로그"
    const val EXTERNAL_BOT_CATALOG_PLANNED = "준비 중"
    const val EXTERNAL_BOT_OPT_IN_OFF = "기본 꺼짐"
    const val EXTERNAL_BOT_PAIRING_UNSUPPORTED = "새 연결 미지원"
    const val CAPABILITIES_ERROR_TITLE = "연결 기능 정보를 불러오지 못했어요"
    const val CAPABILITIES_ERROR_SUBTITLE = "서버 기능 정보를 확인하기 전에는 발송 승인을 잠가요."
    const val REVOKE_ACTION = "연결 해제"
    const val REVOKE_CONFIRM_TITLE = "연결을 해제할까요?"
    const val REVOKE_CONFIRM_BODY = "이 기기에서 연결 해제를 요청해요. 자격 증명 삭제와 차단은 Mac에서 동기화된 뒤 반영돼요."
    const val REVOKE_DESKTOP_ONLY_BODY = "이 기기에서는 원격 해제를 바로 실행할 수 없어요. Mac의 연결 화면에서 해제해 주세요."
    const val SEND_APPROVAL_ACTION = "발송 승인·보류 보기"
    const val SEND_APPROVAL_HINT = "보내는 메시지는 확인 탭에서 승인하거나 보류할 수 있어요."
    const val READ_ONLY_CHANNEL_HINT = "이 채널은 읽기 전용이에요. 발송과 답장은 지원하지 않아요."
    const val DRAFT_ONLY_CHANNEL_HINT = "이 채널은 초안만 저장할 수 있어요. 직접 발송은 지원하지 않아요."
}

internal data class ChannelCapability(
    val summaryKo: String,
    val canRead: Boolean,
    val canSearch: Boolean,
    val canDraft: Boolean,
    val canApproveSend: Boolean,
    val supportsOutboundSend: Boolean,
    val requiresApproval: Boolean = true,
    val supportsAutoIngest: Boolean = false,
    val readOnlyMode: Boolean = !supportsOutboundSend && !canDraft,
) {
    val canReceive: Boolean get() = canRead
    val canSend: Boolean get() = supportsOutboundSend
}

internal fun mcpBotScopeLabel(botCount: Int): String =
    if (botCount <= 0) ConnectionsCopy.MCP_ALL_PERMITTED_BOTS
    else "${ConnectionsCopy.MCP_SELECTED_BOTS_PREFIX} (${botCount}개)"

internal fun mcpBotScopeLabel(targetBotIds: List<String>): String =
    mcpBotScopeLabel(targetBotIds.size)

internal fun mcpScopeModesSummaryKo(mcp: McpConnectionsCapabilities?): String {
    if (mcp == null) return "새 도구 설치는 Mac에서 진행할 수 있어요."
    val modes = mcp.scopeModes.mapNotNull { mode ->
        when (mode) {
            "all_allowed_bots" -> ConnectionsCopy.MCP_ALL_PERMITTED_BOTS
            "selected_bots_only" -> ConnectionsCopy.MCP_SELECTED_BOTS_PREFIX
            else -> null
        }
    }
    val scopeNote = if (modes.isNotEmpty()) "지원 범위: ${modes.joinToString(" · ")}" else null
    val installNote = if (mcp.desktopOnlyInstall) "새 도구 설치는 Mac에서 진행할 수 있어요." else null
    return listOfNotNull(installNote, scopeNote).joinToString(" · ").ifBlank {
        "새 도구 설치는 Mac에서 진행할 수 있어요."
    }
}

private val gmailSendScopes = setOf(
    "https://mail.google.com/",
    "https://mail.google.com",
    "https://www.googleapis.com/auth/gmail.send",
    "https://www.googleapis.com/auth/gmail.compose",
    "https://www.googleapis.com/auth/gmail.modify",
    "gmail.send",
)

private val threadsSendScopes = setOf(
    "threads_content_publish",
)

internal fun gmailHasSendPermission(account: ConnectorHealthSummary?): Boolean {
    if (account == null) return false
    return account.scopes.any { scope ->
        scope.trim().lowercase(Locale.ROOT) in gmailSendScopes
    }
}

internal fun threadsHasSendPermission(account: ConnectorHealthSummary?): Boolean {
    if (account == null) return false
    return account.scopes.any { scope ->
        scope.trim().lowercase(Locale.ROOT) in threadsSendScopes
    }
}

private fun unverifiedChannelCapability(): ChannelCapability = ChannelCapability(
    summaryKo = ConnectionsCopy.CHANNEL_CAPABILITY_UNVERIFIED,
    canRead = false,
    canSearch = false,
    canDraft = false,
    canApproveSend = false,
    supportsOutboundSend = false,
    requiresApproval = true,
    supportsAutoIngest = false,
    readOnlyMode = true,
)

internal fun channelCapabilityFor(
    kind: ExternalConnectorKind,
    account: ConnectorHealthSummary? = null,
    descriptor: ChannelCapabilityDescriptor? = null,
): ChannelCapability {
    val server = descriptor ?: return unverifiedChannelCapability()
    val hasGmailSend = gmailHasSendPermission(account)
    val hasThreadsSend = threadsHasSendPermission(account)
    return when (kind) {
        ExternalConnectorKind.GMAIL -> {
            val allowSend = server.canSendAfterApproval && hasGmailSend
            val allowDraft = server.canDraft && hasGmailSend
            val summary = when {
                allowSend -> ConnectionsCopy.GMAIL_CAPABILITY
                account == null && server.canReceive && server.canSendAfterApproval ->
                    ConnectionsCopy.GMAIL_UNCONNECTED_CAPABILITY
                server.canReceive -> ConnectionsCopy.GMAIL_READ_ONLY_CAPABILITY
                else -> ConnectionsCopy.CHANNEL_CAPABILITY_READ_ONLY_FALLBACK
            }
            ChannelCapability(
                summaryKo = summary,
                canRead = server.canReceive,
                canSearch = server.canReceive,
                canDraft = allowDraft,
                canApproveSend = allowSend,
                supportsOutboundSend = allowSend,
                requiresApproval = true,
                supportsAutoIngest = server.supportsAutoIngest,
                readOnlyMode = server.readOnlyMode || (!allowSend && !allowDraft),
            )
        }
        ExternalConnectorKind.IMAP_SMTP -> {
            val allowSend = server.canSendAfterApproval
            val allowDraft = server.canDraft
            val summary = when {
                !allowSend && !server.supportsSmtp -> ConnectionsCopy.IMAP_CAPABILITY
                allowSend -> ConnectionsCopy.MESSENGER_CAPABILITY
                else -> ConnectionsCopy.CHANNEL_CAPABILITY_READ_ONLY_FALLBACK
            }
            ChannelCapability(
                summaryKo = summary,
                canRead = server.canReceive,
                canSearch = server.canReceive,
                canDraft = allowDraft,
                canApproveSend = allowSend,
                supportsOutboundSend = allowSend,
                requiresApproval = true,
                supportsAutoIngest = server.supportsAutoIngest,
                readOnlyMode = server.readOnlyMode || (!allowSend && !allowDraft),
            )
        }
        ExternalConnectorKind.THREADS -> {
            val allowSend = server.canSendAfterApproval && hasThreadsSend
            val allowDraft = server.canDraft
            val summary = when {
                allowSend && server.canReceive -> ConnectionsCopy.THREADS_CAPABILITY
                allowSend -> ConnectionsCopy.SOCIAL_SEND_CAPABILITY
                account == null && server.canReceive && server.canSendAfterApproval ->
                    ConnectionsCopy.THREADS_UNCONNECTED_CAPABILITY
                server.canReceive -> ConnectionsCopy.THREADS_READ_ONLY_CAPABILITY
                allowDraft -> ConnectionsCopy.CHANNEL_CAPABILITY_DRAFT_ONLY_FALLBACK
                else -> ConnectionsCopy.CHANNEL_CAPABILITY_READ_ONLY_FALLBACK
            }
            ChannelCapability(
                summaryKo = summary,
                canRead = server.canReceive,
                canSearch = false,
                canDraft = allowDraft,
                canApproveSend = allowSend,
                supportsOutboundSend = allowSend,
                requiresApproval = true,
                supportsAutoIngest = server.supportsAutoIngest,
                readOnlyMode = server.readOnlyMode || (!allowSend && !allowDraft),
            )
        }
        ExternalConnectorKind.TELEGRAM,
        ExternalConnectorKind.SLACK,
        ExternalConnectorKind.DISCORD,
        ExternalConnectorKind.WHATSAPP,
        -> {
            val allowSend = server.canSendAfterApproval
            val allowDraft = server.canDraft
            val summary = when {
                allowSend && server.supportsAutoIngest -> ConnectionsCopy.MESSENGER_AUTO_RECEIVE_CAPABILITY
                allowSend -> ConnectionsCopy.MESSENGER_CAPABILITY
                allowDraft -> ConnectionsCopy.CHANNEL_CAPABILITY_DRAFT_ONLY_FALLBACK
                else -> ConnectionsCopy.CHANNEL_CAPABILITY_READ_ONLY_FALLBACK
            }
            ChannelCapability(
                summaryKo = summary,
                canRead = server.canReceive,
                canSearch = false,
                canDraft = allowDraft,
                canApproveSend = allowSend,
                supportsOutboundSend = allowSend,
                requiresApproval = true,
                supportsAutoIngest = server.supportsAutoIngest,
                readOnlyMode = server.readOnlyMode || (!allowSend && !allowDraft),
            )
        }
        ExternalConnectorKind.X,
        ExternalConnectorKind.LINKEDIN,
        -> {
            val allowSend = server.canSendAfterApproval
            val allowDraft = server.canDraft
            val summary = when {
                allowSend && allowDraft -> ConnectionsCopy.SOCIAL_DRAFT_CAPABILITY
                allowSend -> ConnectionsCopy.SOCIAL_SEND_CAPABILITY
                allowDraft -> ConnectionsCopy.CHANNEL_CAPABILITY_DRAFT_ONLY_FALLBACK
                else -> ConnectionsCopy.CHANNEL_CAPABILITY_READ_ONLY_FALLBACK
            }
            ChannelCapability(
                summaryKo = summary,
                canRead = server.canReceive,
                canSearch = false,
                canDraft = allowDraft,
                canApproveSend = allowSend,
                supportsOutboundSend = allowSend,
                requiresApproval = true,
                supportsAutoIngest = server.supportsAutoIngest,
                readOnlyMode = server.readOnlyMode || (!allowSend && !allowDraft),
            )
        }
    }
}

internal fun externalBotLockLabelKo(lock: String): String? =
    when (lock.trim().lowercase(Locale.ROOT)) {
        "read_only" -> "읽기 전용"
        "no_tools" -> "도구 실행 꺼짐"
        "no_host_access" -> "호스트 접근 차단"
        else -> null
    }

internal fun externalBotCatalogNameKo(id: String): String =
    when (id.trim().lowercase(Locale.ROOT)) {
        "muse_ai" -> "Muse AI"
        "pickle" -> "Pickle"
        else -> id.replace('_', ' ').replaceFirstChar { it.titlecase(Locale.ROOT) }
    }

internal fun externalBotCatalogStatusKo(status: String): String =
    when (status.trim().lowercase(Locale.ROOT)) {
        "planned" -> ConnectionsCopy.EXTERNAL_BOT_CATALOG_PLANNED
        "available" -> "데스크톱에서 연결 가능"
        else -> "상태 확인 필요"
    }

internal fun externalBotPolicyNoteKo(caps: ExternalBotsCapabilities?): String {
    if (caps == null) return ConnectionsCopy.EXTERNAL_BOT_DESKTOP_ONLY_BODY
    val locks = caps.fixedSecurityLocks.mapNotNull(::externalBotLockLabelKo)
    val parts = buildList {
        if (locks.isNotEmpty()) add("고정 잠금: ${locks.joinToString(" · ")}")
        if (caps.optInDefaultOff) add(ConnectionsCopy.EXTERNAL_BOT_OPT_IN_OFF)
        if (!caps.pairingSupported) add(ConnectionsCopy.EXTERNAL_BOT_PAIRING_UNSUPPORTED)
        add(ConnectionsCopy.EXTERNAL_BOT_DESKTOP_ONLY_BODY)
    }
    return parts.joinToString(" · ")
}

private val authExpiryMarkers = listOf(
    "expired",
    "unauthorized",
    "401",
    "auth",
    "token",
    "credential",
    "revoked",
    "만료",
    "로그인",
    "자격 증명",
    "철회",
    "인증",
)

internal fun isChannelAuthExpired(account: ConnectorHealthSummary?): Boolean {
    if (account == null) return false
    val error = account.lastError?.trim()?.lowercase(Locale.ROOT).orEmpty()
    val hasAuthError = error.isNotEmpty() && authExpiryMarkers.any { error.contains(it) }
    return when (account.state) {
        ExternalConnectorState.ERROR -> !account.hasCredentials || hasAuthError
        ExternalConnectorState.RECONNECTING -> !account.hasCredentials || hasAuthError
        ExternalConnectorState.PAUSED -> hasAuthError
        ExternalConnectorState.CONNECTED -> !account.hasCredentials
        ExternalConnectorState.DISCONNECTED -> hasAuthError
    }
}

internal fun channelStatusLabel(account: ConnectorHealthSummary?): String = when {
    account == null -> "미연결"
    isChannelAuthExpired(account) -> ConnectionsCopy.EXPIRED_CHANNEL_STATUS
    else -> account.state.labelKo
}

internal fun channelPreservedSettingsNote(account: ConnectorHealthSummary?): String? =
    if (isChannelAuthExpired(account)) ConnectionsCopy.EXPIRED_CHANNEL_PRESERVED else null

internal fun canApproveOutgoingSend(entry: ServiceEntry): Boolean {
    val account = entry.account ?: return false
    val descriptor = entry.serverCapability ?: return false
    return channelCapabilityFor(account.kind, account, descriptor).canApproveSend
}

internal fun hasDesktopOnlyNotice(tab: ConnectionTab): Boolean = when (tab) {
    ConnectionTab.TOOLS,
    ConnectionTab.CHANNELS,
    ConnectionTab.EXTERNAL_BOTS,
    -> true
}

internal enum class ExternalBotFaultKind(val labelKo: String) {
    NONE("정상"),
    WAITING_LIMIT("잠시 기다리는 중"),
    QUOTA_REACHED("한도 도달"),
    SUBSCRIPTION_PAUSED("구독 중지됨"),
    AUTH_EXPIRED("다시 로그인 필요"),
    ROOM_LINK_NEEDED("대화방 연결 필요"),
    TOOL_DISABLED("도구 실행 꺼짐"),
    DISCONNECTED("연결 해제됨"),
    UNAVAILABLE("일시 응답 없음"),
    UNKNOWN("상태 확인 필요"),
}

internal fun classifyExternalBotFault(raw: String?): ExternalBotFaultKind {
    val normalized = raw?.trim()?.lowercase(Locale.ROOT).orEmpty()
    if (normalized.isEmpty()) return ExternalBotFaultKind.NONE
    return when {
        normalized.contains("quota") || normalized.contains("limit_reached") || normalized.contains("한도") ->
            ExternalBotFaultKind.QUOTA_REACHED
        normalized.contains("cooldown") || normalized.contains("cool_down") ||
            normalized.contains("rate_limit") || normalized.contains("backoff") ->
            ExternalBotFaultKind.WAITING_LIMIT
        normalized.contains("subscription") || normalized.contains("paused") ->
            ExternalBotFaultKind.SUBSCRIPTION_PAUSED
        normalized.contains("auth") || normalized.contains("expired") || normalized.contains("unauthorized") ||
            normalized.contains("401") || normalized.contains("token") ->
            ExternalBotFaultKind.AUTH_EXPIRED
        normalized.contains("binding") || normalized.contains("unbound") || normalized.contains("not_bound") ||
            normalized.contains("room_missing") ->
            ExternalBotFaultKind.ROOM_LINK_NEEDED
        (normalized.contains("executed") && normalized.contains("false")) ||
            normalized.contains("tool_blocked") || normalized.contains("read_only") ||
            normalized.contains("tool_disabled") ->
            ExternalBotFaultKind.TOOL_DISABLED
        normalized.contains("disconnected") || normalized.contains("revoked") ->
            ExternalBotFaultKind.DISCONNECTED
        normalized.contains("offline") || normalized.contains("timeout") ||
            normalized.contains("error") || normalized.contains("unavailable") ->
            ExternalBotFaultKind.UNAVAILABLE
        else -> ExternalBotFaultKind.UNKNOWN
    }
}

internal fun externalBotFaultLabelKo(raw: String?): String =
    classifyExternalBotFault(raw).labelKo

internal data class ExternalBotEntry(
    val id: String,
    val name: String,
    val connected: Boolean,
    val allowedRoomCount: Int,
    val rawFaultCode: String? = null,
) {
    val readOnly: Boolean = true
    val toolsEnabled: Boolean = false
    val permissionLabel: String = ConnectionsCopy.EXTERNAL_BOT_CAPABILITY
    val faultKind: ExternalBotFaultKind = classifyExternalBotFault(rawFaultCode)
    val statusLabel: String = when {
        faultKind != ExternalBotFaultKind.NONE && faultKind != ExternalBotFaultKind.TOOL_DISABLED -> faultKind.labelKo
        !connected -> ExternalBotFaultKind.DISCONNECTED.labelKo
        else -> "연결됨"
    }
    val roomSummaryLabel: String =
        if (allowedRoomCount <= 0) "허용된 대화방 없음" else "허용된 대화방 ${allowedRoomCount}개"
}
