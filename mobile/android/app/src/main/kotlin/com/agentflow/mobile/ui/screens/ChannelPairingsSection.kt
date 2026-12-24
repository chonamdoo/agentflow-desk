package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ConnectionExpiredNotice
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.repository.ChannelPairingItem
import com.agentflow.mobile.domain.repository.ChannelPairingKind
import com.agentflow.mobile.domain.repository.ChannelPairingScope
import com.agentflow.mobile.domain.repository.ChannelPairingStatus
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.serialization.SerializationException

internal enum class ChannelPairingsErrorKind(val messageKo: String) {
    UNAUTHORIZED(ConnectionExpiredNotice.MESSAGE_KO),
    FORBIDDEN("이 기기에서 채널 페어링 상태를 볼 권한이 없습니다."),
    HOST_CHANGED("연결된 기기가 바뀌었습니다. 다시 시도하세요."),
    OFFLINE("연결이 끊겼습니다. 네트워크를 확인하고 다시 시도하세요."),
    INVALID_RESPONSE("서버 응답을 확인하지 못했습니다. 잠시 뒤 다시 시도하세요."),
    GENERIC("채널 페어링 상태를 불러오지 못했습니다. 잠시 뒤 다시 시도하세요."),
}

internal sealed interface ChannelPairingsLoadState {
    data object Loading : ChannelPairingsLoadState
    data class Loaded(val overview: ChannelPairingsOverview) : ChannelPairingsLoadState
    data class Error(val kind: ChannelPairingsErrorKind) : ChannelPairingsLoadState
}

internal fun classifyChannelPairingError(error: Throwable?): ChannelPairingsErrorKind {
    if (error is UnauthorizedSessionException) return ChannelPairingsErrorKind.UNAUTHORIZED
    if (error is IOException) return ChannelPairingsErrorKind.OFFLINE
    if (error is SerializationException) return ChannelPairingsErrorKind.INVALID_RESPONSE
    val message = error?.message.orEmpty()
    return when {
        message.contains("권한") -> ChannelPairingsErrorKind.FORBIDDEN
        message.contains("연결된 기기가 바뀌었습니다") -> ChannelPairingsErrorKind.HOST_CHANGED
        message.contains("연결이 끊겼습니다") -> ChannelPairingsErrorKind.OFFLINE
        message.contains("서버 응답을 확인할 수 없습니다") -> ChannelPairingsErrorKind.INVALID_RESPONSE
        else -> ChannelPairingsErrorKind.GENERIC
    }
}

internal fun channelPairingErrorMessage(error: Throwable?): String =
    classifyChannelPairingError(error).messageKo

internal fun channelPairingKindLabel(kind: ChannelPairingKind): String = when (kind) {
    ChannelPairingKind.TELEGRAM -> "Telegram"
    ChannelPairingKind.SLACK -> "Slack"
    ChannelPairingKind.DISCORD -> "Discord"
    ChannelPairingKind.WHATSAPP -> "WhatsApp"
    ChannelPairingKind.MATRIX -> "Matrix"
    ChannelPairingKind.WEBHOOK -> "웹훅"
    ChannelPairingKind.UNKNOWN -> "외부 채널"
}

internal fun channelPairingStatusLabel(status: ChannelPairingStatus): String = when (status) {
    ChannelPairingStatus.PENDING -> "승인 대기"
    ChannelPairingStatus.CONNECTED -> "연결됨"
    ChannelPairingStatus.OWNER_CONNECTED -> "소유자 연결"
}

internal fun channelPairingScopeLabel(scope: ChannelPairingScope): String = when (scope) {
    ChannelPairingScope.BOARD_READ -> "보드 조회"
    ChannelPairingScope.REQUEST_START -> "작업 요청"
    ChannelPairingScope.ACTION_APPROVE -> "승인 처리"
    ChannelPairingScope.RUN_ABORT -> "실행 중단"
    ChannelPairingScope.OTHER -> "추가 권한"
}

internal fun channelPairingProjectScopeLabel(allowedProjectCount: Int): String =
    if (allowedProjectCount <= 0) "모든 프로젝트" else "허용 프로젝트 ${allowedProjectCount}개"

internal fun formatChannelPairingExpiry(
    epochMs: Long,
    zone: ZoneId = ZoneId.systemDefault(),
): String = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm", Locale.KOREA)
    .format(Instant.ofEpochMilli(epochMs).atZone(zone))

internal fun LazyListScope.channelPairingsItems(
    state: ChannelPairingsLoadState,
    onRetry: () -> Unit,
    onOpenDeviceQr: () -> Unit,
    showFailure: Boolean = true,
) {
    item(key = "channel-pairings-header") {
        ScreenTitle(
            text = "채널 페어링",
            subtitle = "승인 대기와 연결된 외부 채널 상태를 읽기 전용으로 확인합니다.",
        )
    }
    item(key = "channel-pairings-mac-notice") {
        NoticeBox(
            title = "승인과 관리는 Mac에서 진행하세요",
            body = "이 기기에서는 상태만 확인할 수 있습니다. 페어링 승인, 새 요청, 연결 해제는 연결된 Mac의 AgentFlow에서 직접 처리하세요.",
            icon = DsIcons.Lock,
            modifier = Modifier.testTag("channel-pairings-mac-notice"),
        )
    }
    when (state) {
        ChannelPairingsLoadState.Loading -> {
            item(key = "channel-pairings-loading") {
                DsCard(modifier = Modifier.testTag("channel-pairings-loading")) {
                    Text(
                        text = "채널 페어링 상태를 불러오는 중입니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = AgentFlowTokens.colors.fg2,
                    )
                }
            }
        }
        is ChannelPairingsLoadState.Error -> if (showFailure) {
            item(key = "channel-pairings-error") {
                NoticeBox(
                    title = "채널 페어링 상태를 불러오지 못했습니다",
                    body = state.kind.messageKo,
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("channel-pairings-error"),
                )
            }
            item(key = "channel-pairings-retry") {
                SecondaryActionButton(
                    label = "다시 시도",
                    onClick = onRetry,
                    icon = DsIcons.Retry,
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = AgentFlowComponentSize.controlMd)
                        .testTag("channel-pairings-retry"),
                )
            }
        }
        is ChannelPairingsLoadState.Loaded -> {
            val overview = state.overview
            if (overview.isEmpty) {
                item(key = "channel-pairings-empty") {
                    NoticeBox(
                        title = "연결되거나 대기 중인 채널이 없습니다",
                        body = "외부 채널에서 페어링을 요청하면 여기에 표시됩니다. 새 채널 연결과 승인은 연결된 Mac의 AgentFlow에서 진행하세요.",
                        emphasized = false,
                        modifier = Modifier.testTag("channel-pairings-empty"),
                    )
                }
            } else {
                item(key = "channel-pairings-pending-label") {
                    SectionLabel("승인 대기 · ${overview.pending.size}")
                }
                if (overview.pending.isEmpty()) {
                    item(key = "channel-pairings-pending-empty") {
                        NoticeBox(
                            title = "승인 대기 중인 요청이 없습니다",
                            body = "",
                            emphasized = false,
                            modifier = Modifier.testTag("channel-pairings-pending-empty"),
                        )
                    }
                } else {
                    itemsIndexed(
                        items = overview.pending,
                        key = { index, _ -> "channel-pairing-pending-$index" },
                    ) { index, item ->
                        ChannelPairingCard(
                            item = item,
                            modifier = Modifier.testTag("channel-pairing-pending-$index"),
                        )
                    }
                }
                item(key = "channel-pairings-connected-label") {
                    SectionLabel("연결된 채널 · ${overview.connected.size}")
                }
                if (overview.connected.isEmpty()) {
                    item(key = "channel-pairings-connected-empty") {
                        NoticeBox(
                            title = "연결된 채널이 없습니다",
                            body = "",
                            emphasized = false,
                            modifier = Modifier.testTag("channel-pairings-connected-empty"),
                        )
                    }
                } else {
                    itemsIndexed(
                        items = overview.connected,
                        key = { index, _ -> "channel-pairing-connected-$index" },
                    ) { index, item ->
                        ChannelPairingCard(
                            item = item,
                            modifier = Modifier.testTag("channel-pairing-connected-$index"),
                        )
                    }
                }
            }
        }
    }
    item(key = "channel-pairings-device-qr-label") {
        SectionLabel("이 모바일 기기 연결")
    }
    item(key = "channel-pairings-device-qr") {
        DsCard(contentPadding = 0) {
            SettingsRow(
                title = "이 기기 QR 연결",
                subtitle = "채널 페어링과 별개 · QR 코드로 이 기기를 Mac에 연결합니다",
                leading = DsIcons.QrGrid,
                onClick = onOpenDeviceQr,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .padding(horizontal = AgentFlowSpacing.s4u)
                    .testTag("channel-pairings-device-qr"),
            )
        }
    }
}

@Composable
private fun ChannelPairingCard(
    item: ChannelPairingItem,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pending = item.status == ChannelPairingStatus.PENDING
    val statusText = channelPairingStatusLabel(item.status)
    val statusTone = if (pending) StatusTone.NEEDS else StatusTone.DONE
    val scopePrefix = if (pending) "요청 권한" else "허용 권한"
    val localActionNote = if (pending) {
        "승인은 연결된 Mac의 AgentFlow에서 확인 코드를 대조해 처리하세요."
    } else {
        "권한 변경과 연결 해제는 연결된 Mac의 AgentFlow에서 진행하세요."
    }

    DsCard(modifier = modifier) {
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            val stacked = maxWidth < AgentFlowComponentSize.controlMd * 6 * LocalDensity.current.fontScale
            val titleBlock: @Composable (Modifier) -> Unit = { titleModifier ->
                Column(
                    modifier = titleModifier,
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = channelPairingKindLabel(item.kind),
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.fg,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = channelPairingProjectScopeLabel(item.allowedProjectCount),
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            }
            if (stacked) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    titleBlock(Modifier.fillMaxWidth())
                    StatusPill(statusText, statusTone)
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    titleBlock(Modifier.weight(1f))
                    StatusPill(statusText, statusTone)
                }
            }
        }
        if (item.scopes.isNotEmpty()) {
            Text(
                text = "$scopePrefix · ${item.scopes.joinToString(" · ", transform = ::channelPairingScopeLabel)}",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )
        }
        item.expiresAtEpochMs?.let { epochMs ->
            Text(
                text = "만료 시각 · ${formatChannelPairingExpiry(epochMs)}",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        Text(
            text = localActionNote,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg3,
        )
    }
}
