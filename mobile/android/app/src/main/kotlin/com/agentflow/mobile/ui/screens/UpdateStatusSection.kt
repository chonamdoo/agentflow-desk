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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.R
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.CliUpdatePhase
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostUpdatesOverview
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
    onRequestProviderCliUpdate: (ProviderId) -> Unit = {},
    onOpenCliUpdatesSettings: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
    isOnline: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val effectiveScope = host?.scope ?: updatesState.activeScope
    val readOnly = UpdateAccessPolicy.isReadOnlyScope(effectiveScope)
    val overview = updatesState.overview

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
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
                text = "모바일 앱 업데이트는 기기 스토어에서 따로 진행합니다. 원격 Nara 서버나 CLI 도구 업데이트와 분리되어 있습니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }

        if (host != null && !isOnline) {
            NaraNote(
                title = "연결이 끊겨 최신 서버·CLI 상태를 확인할 수 없어요",
                reason = "오프라인에서는 마지막 확인 결과를 최신 버전으로 간주하지 않아요. 다시 연결한 뒤 상태를 새로 고쳐 주세요.",
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-server-offline-notice"),
            )
        }

        SectionLabel("원격 Nara 서버 업데이트")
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
                overview = overview,
                scope = effectiveScope,
                isLoading = updatesState.isLoading,
                isRefreshing = updatesState.isRefreshing,
                isOnline = isOnline,
                showOfflineNotice = false,
                onRefreshUpdates = onRefreshUpdates,
            )
        }

        if (host != null) {
            SectionLabel("원격 서버 CLI 도구 상태")
            if (onOpenCliUpdatesSettings != null) {
                SecondaryActionButton(
                    label = "도구별 버전 보기",
                    onClick = onOpenCliUpdatesSettings,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("devices-open-cli-updates-btn"),
                )
            }
            ProviderCliUpdatesReadOnlySection(
                host = host,
                updatesState = updatesState,
                onRefreshUpdates = onRefreshUpdates,
                showRefreshButton = false,
                isOnline = isOnline,
                showOfflineNotice = false,
            )
            if (overview.serverUpdate?.checkConfigured == false && overview.serverUpdateError.isNullOrBlank()) {
                SecondaryActionButton(
                    label = if (updatesState.isRefreshing) "상태 확인 중" else "CLI 상태 다시 확인",
                    onClick = onRefreshUpdates,
                    enabled = isOnline && !updatesState.isRefreshing,
                    icon = DsIcons.Retry,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("provider-cli-readonly-refresh-btn"),
                )
            }
            if (overview.systemCliTools.isNotEmpty()) {
                DsCard(modifier = Modifier.testTag("update-system-cli-card")) {
                    Text(
                        text = "호스트 기본 도구",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.fg,
                    )
                    overview.systemCliTools.forEachIndexed { idx, tool ->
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
                                val version = tool.version
                                val subtitle = when {
                                    version != null && tool.installState != CliInstallState.READY && tool.message.isNotBlank() ->
                                        "$version · ${tool.message}"
                                    version != null -> version
                                    else -> tool.message.ifBlank { tool.statusPillLabelKo }
                                }
                                Text(
                                    text = subtitle,
                                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                                    color = tokens.fg3,
                                )
                            }
                            StatusPill(tool.statusPillLabelKo, tool.installState.tone)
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
    overview: HostUpdatesOverview,
    scope: String?,
    isLoading: Boolean,
    isRefreshing: Boolean,
    isOnline: Boolean = true,
    showOfflineNotice: Boolean = true,
    onRefreshUpdates: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val status: ServerDeskUpdateStatus? = overview.serverUpdate
    val healthyCache = overview.serverHealthyCache
    val loadError: String? = overview.serverUpdateError
    val checkUnconfigured = status?.checkConfigured == false && loadError.isNullOrBlank()
    val notCheckedLabel = stringResource(R.string.update_check_off)
    val failedWithBlankCurrent = status != null &&
        (status.phase == ServerUpdatePhase.FAILED || !status.installError.isNullOrBlank()) &&
        status.currentVersion.isBlank()
    val runningVersion = when {
        failedWithBlankCurrent -> "확인 불가"
        status != null && status.currentVersion.isNotBlank() -> status.currentVersion
        status == null && !loadError.isNullOrBlank() -> "확인 불가"
        else -> fallbackServerVersion?.takeIf { it.isNotBlank() } ?: "확인 불가"
    }

    DsCard(modifier = Modifier.testTag("update-server-card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "Nara 서버",
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
            )
            val (pillText, pillTone) = when {
                !isOnline -> "오프라인" to StatusTone.NEEDS
                status == null && isLoading -> "확인 중" to StatusTone.IDLE
                !loadError.isNullOrBlank() -> "확인 실패" to StatusTone.FAILED
                status?.phase == ServerUpdatePhase.FAILED || !status?.installError.isNullOrBlank() ->
                    "설치 실패" to StatusTone.FAILED
                status?.phase == ServerUpdatePhase.INSTALLING -> "설치 중" to StatusTone.NEEDS
                status?.phase == ServerUpdatePhase.INSTALLED -> "설치 완료" to StatusTone.NEEDS
                status?.phase == ServerUpdatePhase.RESTARTING -> "재시작 중" to StatusTone.NEEDS
                status?.checkConfigured == false -> notCheckedLabel to StatusTone.IDLE
                status?.effectiveUpdateAvailable == true -> "새 버전 있음" to StatusTone.NEEDS
                status?.checkEnabled == false -> "확인 꺼짐" to StatusTone.IDLE
                !status?.checkError.isNullOrBlank() -> "확인 오류" to StatusTone.FAILED
                status?.isConfirmedUpToDate == true -> "최신 버전" to StatusTone.DONE
                status != null && (!status.hasValidCurrentSemVer || (!status.latestVersion.isNullOrBlank() && !status.hasValidLatestSemVer)) ->
                    "확인 불가" to StatusTone.IDLE
                else -> "확인 대기" to StatusTone.IDLE
            }
            StatusPill(pillText, pillTone)
        }

        if (!isOnline && showOfflineNotice) {
            NoticeBox(
                title = "연결이 끊겨 최신 서버 상태를 확인할 수 없어요",
                body = "오프라인에서는 마지막 확인 결과를 최신 버전으로 간주하지 않아요. 다시 연결한 뒤 상태를 새로 고쳐 주세요.",
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-server-offline-notice"),
            )
        }

        if (!loadError.isNullOrBlank()) {
            NoticeBox(
                title = if (healthyCache != null) {
                    "최신 서버 업데이트 확인 실패 (마지막 정상 관측 별도 표시)"
                } else {
                    "서버 업데이트 상태를 불러오지 못했습니다"
                },
                body = loadError,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-server-load-error"),
            )
        }

        KeyValueRow("실행 버전", runningVersion)
        if (healthyCache != null && (status == null || failedWithBlankCurrent)) {
            val cacheDetail = if (failedWithBlankCurrent) {
                "${healthyCache.version} (유지 미확인)"
            } else {
                val latestPart = healthyCache.latestVersion?.let { " / 최신 $it" }.orEmpty()
                "${healthyCache.version}$latestPart (캐시)"
            }
            KeyValueRow("마지막 정상 관측", cacheDetail)
        }
        status?.let { s ->
            val latestVersion = s.latestVersion
            KeyValueRow(
                "최신 판 확인",
                when {
                    !s.checkConfigured -> notCheckedLabel
                    !s.checkEnabled -> "꺼짐 (${s.mode.labelKo})"
                    !latestVersion.isNullOrBlank() -> latestVersion
                    !s.checkError.isNullOrBlank() -> "확인 실패"
                    else -> "확인 불가"
                },
            )
            KeyValueRow("설치 출처", s.source.labelKo)
            KeyValueRow("진행 상태", s.phase.labelKo)
            s.progressMessage?.let { KeyValueRow("진행 정보", it) }
            s.targetVersion?.let { KeyValueRow("대상 버전", it) }
            s.rollbackTo?.let { KeyValueRow("복원 대상", it) }
            val preserved = s.preservedVersionAfterFailure
            if (preserved != null) {
                NoticeBox(
                    title = "기존 버전 유지: $preserved",
                    body = s.installError ?: "설치 또는 검증이 실패해 기존 실행 버전을 그대로 유지합니다.",
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("update-server-preserved-version"),
                )
            } else if (s.phase == ServerUpdatePhase.FAILED || !s.installError.isNullOrBlank()) {
                NoticeBox(
                    title = "서버 업데이트 실패 · 기존 버전 유지 미확인",
                    body = s.installError ?: "설치 또는 검증에 실패했습니다.",
                    tone = NoticeTone.DANGER,
                    modifier = Modifier.testTag("update-server-failed-unpreserved"),
                )
            }
            if (!s.checkConfigured) {
                Text(
                    text = stringResource(R.string.update_check_unconfigured),
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("update-server-unconfigured"),
                )
            }
            s.checkError?.let { err ->
                NoticeBox(title = "업데이트를 확인하지 못했어요", body = err, tone = NoticeTone.DANGER)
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
        }

        val blockReason = UpdateAccessPolicy.resolveServerRemoteInstallBlock(
            scope = scope,
            capability = overview.appSelfUpdateCapability,
            hostMode = overview.hostMode,
            estopActive = overview.estopActive,
            runtimeBlock = overview.serverRuntimeBlockReason ?: status?.remoteInstallBlockedReason,
        )
        if (blockReason != null && (status != null || healthyCache != null || !loadError.isNullOrBlank())) {
            NoticeBox(
                title = "원격 설치 차단 · ${blockReason.labelKo}",
                body = blockReason.detailKo,
                icon = DsIcons.Lock,
                modifier = Modifier.testTag("update-server-remote-blocked"),
            )
        }

        if (!checkUnconfigured) {
            SecondaryActionButton(
                label = if (isRefreshing) "업데이트 확인 중" else "업데이트 상태 다시 확인",
                onClick = onRefreshUpdates,
                enabled = isOnline && !isRefreshing,
                icon = DsIcons.Retry,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("update-refresh-check-btn"),
            )
        }
    }
}

@Composable
private fun ProviderCliUpdateCard(
    tool: ProviderCliToolStatus,
    scope: String?,
    cliUpdateCapability: CapabilityDecision,
    isOnline: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val (resolvedAccess, policyBlockMsg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
        scope = scope,
        capability = cliUpdateCapability,
        probeAccess = tool.remoteUpdateAccess,
    )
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
            StatusPill(tool.statusPillLabelKo, tool.installState.tone)
        }

        val currentVer = tool.currentVersion
        val currentVersionText = when {
            tool.isCurrentlyRunnable && !currentVer.isNullOrBlank() -> currentVer
            tool.installState == CliInstallState.BROKEN -> "실행 불가 (깨진 설치)"
            tool.installState == CliInstallState.MISSING -> "미설치"
            else -> "확인 불가"
        }
        KeyValueRow("현재 버전", currentVersionText)
        val healthyCache = tool.lastHealthyCache
        if ((!tool.isCurrentlyRunnable || tool.currentVersion.isNullOrBlank()) && healthyCache != null) {
            val cacheSuffix = when {
                tool.installState == CliInstallState.BROKEN -> "현재 실행 불가 · 깨진 설치"
                tool.installState == CliInstallState.MISSING -> "현재 미설치"
                tool.installState == CliInstallState.UNKNOWN -> "현재 확인 불가"
                else -> "유지 미확인"
            }
            KeyValueRow("마지막 정상 관측", "${healthyCache.version} ($cacheSuffix)")
        } else {
            val unconfirmed = tool.unconfirmedObservedVersion
            if ((!tool.isCurrentlyRunnable || tool.currentVersion.isNullOrBlank()) && !unconfirmed.isNullOrBlank()) {
                val suffix = when {
                    tool.installState == CliInstallState.BROKEN -> "충돌 · 깨진 설치"
                    tool.installState == CliInstallState.MISSING -> "충돌 · 현재 미설치"
                    else -> "유지 미확인"
                }
                KeyValueRow("미확인 관측", "$unconfirmed ($suffix)")
            }
        }
        KeyValueRow(
            "새 판 확인",
            if (!isOnline) {
                "오프라인 (확인 불가)"
            } else {
                when (tool.checkStatus) {
                    com.agentflow.mobile.core.model.CliUpdateCheckStatus.UPDATE_AVAILABLE ->
                        tool.latestVersion?.takeIf { it.isNotBlank() }?.let { "새 버전 있음 ($it)" } ?: "새 버전 있음"
                    com.agentflow.mobile.core.model.CliUpdateCheckStatus.UP_TO_DATE ->
                        tool.latestVersion?.takeIf { it.isNotBlank() }?.let { "최신 ($it)" } ?: "최신"
                    com.agentflow.mobile.core.model.CliUpdateCheckStatus.UNSUPPORTED_INSTALL_METHOD ->
                        "지원하지 않는 설치 방식"
                    com.agentflow.mobile.core.model.CliUpdateCheckStatus.UNAVAILABLE ->
                        tool.latestVersion?.takeIf { it.isNotBlank() } ?: "새 판 확인 불가"
                    com.agentflow.mobile.core.model.CliUpdateCheckStatus.CHECK_ON_HOST ->
                        "컴퓨터에서 확인"
                }
            },
        )
        UpdateAccessPolicy.installMethodLabelKo(tool.installMethod)?.let { methodLabel ->
            KeyValueRow("설치 방식", methodLabel)
        }
        tool.checkedAt?.let { checkedAt ->
            KeyValueRow("확인 시각", checkedAt)
        }
        tool.autoUpdate?.let { auto ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "자동 업데이트 (읽기 전용)",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
                StatusPill(auto.badgeLabelKo, auto.badgeTone)
            }
            UpdateAccessPolicy.deferReasonLabelKo(auto.deferReason)?.let { deferLabel ->
                KeyValueRow(
                    "대기 사유",
                    if (auto.nextEligibleAt != null) "$deferLabel · ${auto.nextEligibleAt}" else deferLabel,
                )
            }
            auto.autoPausedReason?.let { pausedReason ->
                NoticeBox(
                    title = "자동 업데이트 일시 중지",
                    body = "데스크톱에서 원인을 확인한 뒤 수동 갱신 또는 설정 재적용으로 해제하세요 ($pausedReason).",
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("update-cli-auto-paused-${tool.provider.wire}"),
                )
            }
        }
        KeyValueRow("원격 갱신 경계", resolvedAccess.labelKo)
        tool.probeError?.let { probeErr ->
            val probeTitle = if (tool.probeHttpStatus == 409) {
                "CLI 업데이트 보류 · 충돌 (HTTP 409)"
            } else {
                "CLI 업데이트 상태 조회 실패"
            }
            NoticeBox(
                title = probeTitle,
                body = probeErr,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-cli-probe-error-${tool.provider.wire}"),
            )
        }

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
                UpdateAccessPolicy.outcomeDetailLabelKo(record.outcomeDetail)?.let { detailLabel ->
                    KeyValueRow("판정 세부", detailLabel)
                }
                if (record.outcome == CliUpdateOutcome.FAILED) {
                    val kept = tool.preservedVersionAfterFailure
                    if (kept != null) {
                        NoticeBox(
                            title = "기존 버전 유지: $kept",
                            body = record.detail.ifBlank { "CLI 업데이트가 실패해 기존 실행 파일과 버전을 유지합니다." },
                            tone = NoticeTone.DANGER,
                            modifier = Modifier.testTag("update-cli-preserved-${tool.provider.wire}"),
                        )
                    } else {
                        val failTitle = when {
                            tool.isConfirmedUnrunnable -> "업데이트 실패 · 현재 실행 불가"
                            tool.isUnknownState -> "업데이트 실패 · 현재 상태 확인 불가"
                            else -> "업데이트 실패 · 기존 버전 일치 미확인"
                        }
                        NoticeBox(
                            title = failTitle,
                            body = record.detail.ifBlank { "현재 실행 가능한 기존 버전이 확인되지 않았습니다." },
                            tone = NoticeTone.DANGER,
                            modifier = Modifier.testTag("update-cli-unpreserved-${tool.provider.wire}"),
                        )
                    }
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

        tool.postUpdateCheck?.let { postCheck ->
            HorizontalDivider(color = tokens.line)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "설치 후 기능 확인",
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg2,
                )
                StatusPill(postCheck.status.labelKo, postCheck.status.tone)
            }
            if (postCheck.issues.isNotEmpty()) {
                NoticeBox(
                    title = "확인 필요 항목",
                    body = postCheck.issues.joinToString("\n"),
                    tone = NoticeTone.WARN,
                    modifier = Modifier.testTag("update-cli-post-check-${tool.provider.wire}"),
                )
            }
        }

        if (tool.afReinstallNeeded) {
            val reinstallRoots = tool.afReinstallRoots
            val rootsText = when {
                reinstallRoots == null -> "등록된 af 저장소 목록을 데스크톱에서 다시 확인하세요."
                reinstallRoots.isEmpty() -> "데스크톱에서 af 프로젝트 재설치를 진행하세요."
                else -> reinstallRoots.joinToString("\n")
            }
            NoticeBox(
                title = "이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다",
                body = rootsText,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-cli-reinstall-${tool.provider.wire}"),
            )
        }

        val blockText = when {
            tool.isConfirmedUnrunnable ->
                "설치되지 않았거나 깨진 CLI는 원격으로 설치하지 않습니다. 데스크톱에서 직접 설치하세요."
            tool.isUnknownState && resolvedAccess == RemoteUpdateAccess.AVAILABLE ->
                "CLI 설치 상태를 확인하지 못해 원격 업데이트를 허용하지 않습니다."
            else ->
                policyBlockMsg
                    ?: tool.remoteBlockMessage
                    ?: "설치와 자동 업데이트 설정은 연결된 컴퓨터(웹 · Mac)에서만 관리합니다."
        }
        Text(
            text = blockText,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
            modifier = Modifier.testTag("update-cli-blocked-copy-${tool.provider.wire}"),
        )
    }
}

@Composable
fun ProviderCliUpdatesReadOnlySection(
    host: HostProfile?,
    updatesState: UpdatesUiState,
    onRefreshUpdates: () -> Unit,
    showRefreshButton: Boolean = true,
    modifier: Modifier = Modifier,
    isOnline: Boolean = true,
    showOfflineNotice: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val effectiveScope = host?.scope ?: updatesState.activeScope
    val readOnly = UpdateAccessPolicy.isReadOnlyScope(effectiveScope)
    val overview = updatesState.overview

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("provider-cli-updates-readonly-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Text(
            text = "설치와 자동 업데이트 설정은 연결된 컴퓨터(웹 · Mac)에서만 관리합니다. 모바일에서는 연결된 컴퓨터의 CLI 버전과 상태를 읽기 전용으로 확인합니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
            modifier = Modifier.testTag("provider-cli-readonly-banner"),
        )
        if (showOfflineNotice && (host == null || !isOnline)) {
            NoticeBox(
                title = "연결이 끊겨 최신 CLI 상태를 확인할 수 없어요",
                body = "오프라인에서는 마지막 확인 상태를 최신으로 간주하지 않아요. 연결이 복구된 뒤 다시 확인해 주세요.",
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("provider-cli-offline-notice"),
            )
        }
        overview.setupError?.let { setupError ->
            NoticeBox(
                title = if (overview.hasProviderHealthyCache) {
                    "CLI 설치 진단을 다시 불러오지 못했습니다 (이전 정상 관측 별도 표시)"
                } else {
                    "CLI 설치 진단을 불러오지 못했습니다"
                },
                body = setupError,
                tone = NoticeTone.WARN,
                modifier = Modifier.testTag("update-setup-error-notice"),
            )
        }
        overview.setupWarnings.forEach { warning ->
            NoticeBox(
                title = "CLI 진단 경고",
                body = warning,
                tone = NoticeTone.WARN,
            )
        }
        if (updatesState.isLoading && overview.providerCliTools.isEmpty()) {
            Text(
                text = "서버 CLI 상태를 불러오는 중입니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        } else {
            val tools = if (overview.providerCliTools.isNotEmpty()) {
                overview.providerCliTools
            } else {
                overview.providers.entries.map { entry ->
                    val (access, msg) = UpdateAccessPolicy.resolveProviderCliRemoteAccess(
                        scope = effectiveScope,
                        capability = overview.providersCliUpdateCapability,
                        probeAccess = if (readOnly) RemoteUpdateAccess.READ_ONLY_BLOCKED else RemoteUpdateAccess.CAPABILITY_UNKNOWN,
                    )
                    ProviderCliToolStatus(
                        provider = entry.id,
                        providerName = entry.displayName,
                        installState = CliInstallState.UNKNOWN,
                        remoteUpdateAccess = access,
                        remoteBlockMessage = msg,
                    )
                }
            }
            if (tools.isEmpty()) {
                Text(
                    text = "연결된 컴퓨터에서 프로바이더 목록을 받지 못했습니다. 연결을 확인하세요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            tools.forEach { tool ->
                ProviderCliUpdateCard(
                    tool = tool,
                    scope = effectiveScope,
                    cliUpdateCapability = overview.providersCliUpdateCapability,
                    isOnline = isOnline,
                )
            }
        }
        if (showRefreshButton && !UpdateAccessPolicy.isMobileScope(effectiveScope)) {
            SecondaryActionButton(
                label = if (updatesState.isRefreshing) "상태 확인 중" else "CLI 상태 다시 확인",
                onClick = onRefreshUpdates,
                enabled = isOnline && !updatesState.isRefreshing,
                icon = DsIcons.Retry,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("provider-cli-readonly-refresh-btn"),
            )
        }
    }
}
