package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.CliUpdatePhase
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderCliToolStatus
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.ServerDeskUpdateStatus
import com.agentflow.mobile.core.model.ServerUpdatePhase
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.model.UpdatesUiState

@Composable
fun UpdateStatusSection(
    host: HostProfile?,
    fallbackServerVersion: String?,
    updatesState: UpdatesUiState,
    onRefreshUpdates: () -> Unit,
    onRequestProviderCliUpdate: (CliProviderId) -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val readOnly = UpdateAccessPolicy.isReadOnlyScope(host?.scope ?: updatesState.activeScope)

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        SectionLabel("이 기기 · 스토어 앱 업데이트")
        DsCard(modifier = Modifier.testTag("update-android-app-card")) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Android 앱",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                )
                StatusPill("스토어 관리", StatusTone.IDLE)
            }
            KeyValueRow("앱 버전", updatesState.androidApp.installedVersion.ifBlank { "미확인" })
            KeyValueRow("업데이트 경로", updatesState.androidApp.channelLabel)
            Text(
                text = "모바일 앱 업데이트는 기기 스토어에서 따로 진행합니다. 원격 Desk 서버나 CLI 도구 업데이트와 분리되어 있습니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }

        SectionLabel("원격 Desk 서버 업데이트")
        if (host == null) {
            NoticeBox(
                title = "호스트가 연결되어 있지 않습니다",
                body = "데스크톱 호스트를 연결해야 서버와 CLI 도구 업데이트 상태를 확인할 수 있습니다.",
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-host-offline-notice"),
            )
        } else {
            ServerUpdateCard(
                fallbackServerVersion = fallbackServerVersion,
                status = updatesState.overview.serverUpdate,
                loadError = updatesState.overview.serverUpdateError,
                isLoading = updatesState.isLoading,
                isRefreshing = updatesState.isRefreshing,
                readOnly = readOnly,
                onRefreshUpdates = onRefreshUpdates,
            )
        }

        if (host != null) {
            SectionLabel("원격 서버 CLI 도구 상태")
            updatesState.overview.setupError?.let { setupError ->
                NoticeBox(
                    title = "CLI 설치 진단을 불러오지 못했습니다",
                    body = setupError,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("update-setup-error-notice"),
                )
            }
            updatesState.overview.setupWarnings.forEach { warning ->
                NoticeBox(
                    title = "CLI 진단 경고",
                    body = warning,
                    tone = NoticeTone.WARN,
                )
            }
            if (updatesState.isLoading && updatesState.overview.providerCliTools.isEmpty()) {
                Text(
                    text = "서버 CLI 상태를 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            } else {
                val tools = if (updatesState.overview.providerCliTools.isNotEmpty()) {
                    updatesState.overview.providerCliTools
                } else {
                    CliProviderId.entries.map { provider ->
                        ProviderCliToolStatus(
                            provider = provider,
                            remoteUpdateAccess = if (readOnly) {
                                RemoteUpdateAccess.READ_ONLY_BLOCKED
                            } else {
                                RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED
                            },
                        )
                    }
                }
                tools.forEach { tool ->
                    ProviderCliUpdateCard(
                        tool = tool,
                        readOnly = readOnly,
                        isMutating = updatesState.isMutating,
                        onRequestUpdate = { onRequestProviderCliUpdate(tool.provider) },
                    )
                }
            }
            if (updatesState.overview.systemCliTools.isNotEmpty()) {
                DsCard(modifier = Modifier.testTag("update-system-cli-card")) {
                    Text(
                        text = "호스트 기본 도구",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.fg,
                    )
                    updatesState.overview.systemCliTools.forEachIndexed { idx, tool ->
                        if (idx > 0) HorizontalDivider(color = tokens.line)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = tool.label,
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = tokens.fg,
                                )
                                Text(
                                    text = tool.version ?: tool.message.ifBlank { tool.installState.labelKo },
                                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                                    color = tokens.fg3,
                                )
                            }
                            StatusPill(tool.installState.labelKo, tool.installState.tone)
                        }
                    }
                }
            }
            updatesState.lastActionError?.let { err ->
                NoticeBox(
                    title = "원격 업데이트 차단 · 오류",
                    body = err,
                    icon = DsIcons.Lock,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("update-action-error-notice"),
                )
            }
            updatesState.lastActionMessage?.let { msg ->
                Text(
                    text = msg,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                    modifier = Modifier.testTag("update-action-status-text"),
                )
            }
        }
    }
}

@Composable
private fun ServerUpdateCard(
    fallbackServerVersion: String?,
    status: ServerDeskUpdateStatus?,
    loadError: String?,
    isLoading: Boolean,
    isRefreshing: Boolean,
    readOnly: Boolean,
    onRefreshUpdates: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val runningVersion = status?.currentVersion?.takeIf { it.isNotBlank() }
        ?: fallbackServerVersion?.takeIf { it.isNotBlank() }
        ?: "미확인"

    DsCard(modifier = Modifier.testTag("update-server-card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "Desk 서버",
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
            )
            val (pillText, pillTone) = when {
                status == null && isLoading -> "확인 중" to StatusTone.IDLE
                status == null && !loadError.isNullOrBlank() -> "확인 실패" to StatusTone.FAILED
                status?.phase == ServerUpdatePhase.FAILED || !status?.installError.isNullOrBlank() ->
                    "설치 실패" to StatusTone.FAILED
                status?.phase == ServerUpdatePhase.INSTALLING -> "다운로드 · 설치 중" to StatusTone.NEEDS
                status?.phase == ServerUpdatePhase.INSTALLED -> "재시작 대기" to StatusTone.NEEDS
                status?.phase == ServerUpdatePhase.RESTARTING -> "재시작 중" to StatusTone.NEEDS
                status?.updateAvailable == true -> "새 버전 있음" to StatusTone.NEEDS
                status?.checkEnabled == false -> "확인 꺼짐" to StatusTone.IDLE
                status?.latestVersion != null -> "최신 버전" to StatusTone.DONE
                else -> "확인 대기" to StatusTone.IDLE
            }
            StatusPill(pillText, pillTone)
        }

        KeyValueRow("실행 버전", runningVersion)
        status?.let { s ->
            val latestVersion = s.latestVersion
            KeyValueRow(
                "최신 판 확인",
                when {
                    !s.checkEnabled -> "꺼짐 (${s.mode.labelKo})"
                    !latestVersion.isNullOrBlank() -> latestVersion
                    !s.checkError.isNullOrBlank() -> "확인 실패"
                    else -> "미확인"
                },
            )
            KeyValueRow("단계 분리", "${s.phase.labelKo} · ${s.source.labelKo}")
            s.targetVersion?.let { KeyValueRow("대상 버전", it) }
            s.rollbackTo?.let { KeyValueRow("복원 대상", it) }
            s.preservedVersionAfterFailure?.let { kept ->
                NoticeBox(
                    title = "기존 버전 유지: $kept",
                    body = s.installError ?: "설치 또는 검증이 실패해 기존 실행 버전을 그대로 유지합니다.",
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("update-server-preserved-version"),
                )
            }
            s.checkError?.let { err ->
                Text(
                    text = "확인 오류: $err",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.failed,
                )
            }
            s.warning?.let { warn ->
                NoticeBox(
                    title = "서버 업데이트 경고",
                    body = warn,
                    tone = NoticeTone.WARN,
                )
            }
            if (s.manualUpdateCommand.isNotBlank()) {
                KeyValueRow("수동 명령", s.manualUpdateCommand)
            }
            val blockReason = s.remoteInstallBlockedReason
                ?: if (readOnly) UpdateRemoteBlockReason.READ_ONLY_SCOPE else UpdateRemoteBlockReason.CAPABILITY_DISABLED
            NoticeBox(
                title = "원격 설치 차단 · ${blockReason.labelKo}",
                body = blockReason.detailKo,
                icon = DsIcons.Lock,
                emphasized = false,
                modifier = Modifier.testTag("update-server-remote-blocked"),
            )
        } ?: loadError?.let { err ->
            NoticeBox(
                title = "서버 업데이트 상태를 불러오지 못했습니다",
                body = err,
                tone = NoticeTone.WARN,
            )
        }

        SecondaryActionButton(
            label = if (isRefreshing) "업데이트 확인 중" else "업데이트 상태 다시 확인",
            onClick = onRefreshUpdates,
            enabled = !isRefreshing,
            icon = DsIcons.Retry,
            modifier = Modifier
                .fillMaxWidth()
                .testTag("update-refresh-check-btn"),
        )
    }
}

@Composable
private fun ProviderCliUpdateCard(
    tool: ProviderCliToolStatus,
    readOnly: Boolean,
    isMutating: Boolean,
    onRequestUpdate: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = Modifier.testTag("update-cli-card-${tool.provider.wire}")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = tool.label,
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
            )
            StatusPill(tool.installState.labelKo, tool.installState.tone)
        }

        KeyValueRow(
            "현재 버전",
            tool.currentVersion?.takeIf { it.isNotBlank() }
                ?: if (tool.installState == CliInstallState.BROKEN) "실행 불가 (깨진 설치)" else "미설치",
        )
        KeyValueRow(
            "새 판 확인",
            tool.latestVersion?.takeIf { it.isNotBlank() } ?: "새 판 확인 불가",
        )
        KeyValueRow(
            "원격 갱신 경계",
            when {
                readOnly -> RemoteUpdateAccess.READ_ONLY_BLOCKED.labelKo
                else -> tool.remoteUpdateAccess.labelKo
            },
        )

        if (tool.updatePhase == CliUpdatePhase.UPDATING) {
            StatusPill("업데이트 중", StatusTone.NEEDS)
        } else {
            tool.lastUpdate?.let { record ->
                HorizontalDivider(color = tokens.line)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "최근 CLI 갱신",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg2,
                    )
                    StatusPill(record.outcome.labelKo, record.outcome.tone)
                }
                if (record.beforeVersion != null || record.afterVersion != null) {
                    KeyValueRow(
                        "버전 변화",
                        "${record.beforeVersion ?: "?"} → ${record.afterVersion ?: "?"}",
                    )
                }
                if (record.outcome == CliUpdateOutcome.FAILED) {
                    val kept = tool.preservedVersionAfterFailure
                    NoticeBox(
                        title = if (kept != null) "기존 버전 유지: $kept" else "업데이트 실패",
                        body = record.detail.ifBlank { "CLI 업데이트가 실패해 기존 실행 파일과 버전을 유지합니다." },
                        tone = NoticeTone.DANGER,
                        modifier = Modifier.testTag("update-cli-preserved-${tool.provider.wire}"),
                    )
                }
            }
        }

        if (tool.brokenExecutables.isNotEmpty()) {
            HorizontalDivider(color = tokens.line)
            tool.brokenExecutables.forEach { broken ->
                val targetLine = broken.target?.let { " → $it" }.orEmpty()
                NoticeBox(
                    title = "깨진 실행 파일 (${broken.code})",
                    body = "${broken.path}$targetLine\n${broken.reason}",
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("update-cli-broken-${tool.provider.wire}"),
                )
            }
        } else if (tool.setupMessage.isNotBlank() && tool.installState != CliInstallState.READY) {
            Text(
                text = tool.setupMessage,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }

        if (tool.afReinstallNeeded) {
            val reinstallRoots = tool.afReinstallRoots
            val rootsText = when {
                reinstallRoots == null -> "등록된 af 저장소 목록을 데스크톱에서 다시 확인하세요."
                reinstallRoots.isEmpty() -> "남은 저장소가 없습니다."
                else -> reinstallRoots.joinToString("\n")
            }
            NoticeBox(
                title = "이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다",
                body = rootsText,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-cli-reinstall-${tool.provider.wire}"),
            )
        }

        if (UpdateAccessPolicy.canRequestProviderCliUpdate(
                scope = if (readOnly) "mobile:readonly" else "mobile:standard",
                tool = tool,
            )
        ) {
            SecondaryActionButton(
                label = if (isMutating) "요청 중" else "${tool.label} 업데이트",
                onClick = onRequestUpdate,
                enabled = !isMutating,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("update-cli-trigger-${tool.provider.wire}"),
            )
        } else {
            val blockText = tool.remoteBlockMessage ?: when {
                readOnly -> UpdateRemoteBlockReason.READ_ONLY_SCOPE.detailKo
                tool.remoteUpdateAccess == RemoteUpdateAccess.CAPABILITY_UNAVAILABLE ->
                    UpdateRemoteBlockReason.CAPABILITY_DISABLED.detailKo
                !tool.installed -> "설치되지 않았거나 깨진 CLI는 원격으로 설치하지 않습니다. 데스크톱에서 직접 설치하세요."
                else -> UpdateRemoteBlockReason.MOBILE_SESSION_FORBIDDEN.detailKo
            }
            Text(
                text = blockText,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
                modifier = Modifier.testTag("update-cli-blocked-copy-${tool.provider.wire}"),
            )
        }
    }
}
