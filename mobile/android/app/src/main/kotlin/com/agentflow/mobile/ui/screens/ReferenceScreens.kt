package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SnackbarSurface
import com.agentflow.mobile.core.designsystem.components.StatusGlyphIcon
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.WaitingKindChip
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.navigation.ShellAction
import com.agentflow.mobile.navigation.ShellUiState
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.ui.ShellNavigation
import com.agentflow.mobile.ui.components.BotAvatar

/** The design-system reference pages: the mobile vocabulary rendered with the real components. */
@Composable
fun ReferenceScreen(
    page: String,
    ongoingText: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onCloseSettings: (() -> Unit)? = null,
) {
    SettingsLayerList(onCloseSettings, modifier, onBack) {
        when (page) {
            "capabilities" -> capabilities()
            "tabs" -> tabs(ongoingText)
            "badges" -> badges()
            "buttons" -> buttons()
            "characters" -> characters()
            "tokens" -> tokens()
        }
    }
}

private val BiometricGated = listOf("결제 승인", "영구 삭제 승인", "전체 봇 멈춤 해제", "Diff·증거 열람")
private val BiometricFree = listOf("외부 전송 · 범위 밖에 쓰기", "산출물 검수 서명", "거버넌스 1-클릭 조치", "작업 상태 조회 · 허용된 조치 실행")
private val Forbidden = listOf(
    "작업 넘겨받기" to "데스크톱 전용",
    "시크릿 원문 보기" to "차단",
    "백업 원본 API" to "403",
    "확인 기준·안전 규칙 편집" to "금지",
    "음성 승인" to "금지",
)

private fun androidx.compose.foundation.lazy.LazyListScope.capabilities() {
    item { ScreenTitle("모바일 능력 경계") }
    item {
        Text(
            "모바일은 승인과 검토만 하는 원격 화면입니다.",
            style = MaterialTheme.typography.bodyLarge,
            color = AgentFlowTokens.colors.fg2,
        )
    }
    item { SectionLabel("생체 인증 후 가능") }
    items(BiometricGated.size) { CapabilityRow(BiometricGated[it], "지문 인증", allowed = true, accent = true) }
    item { SectionLabel("생체 인증 없이 가능") }
    items(BiometricFree.size) { CapabilityRow(BiometricFree[it], null, allowed = true, accent = false) }
    item { SectionLabel("모바일에서 불가") }
    items(Forbidden.size) { CapabilityRow(Forbidden[it].first, Forbidden[it].second, allowed = false, accent = false) }
}

@Composable
private fun CapabilityRow(label: String, trailing: String?, allowed: Boolean, accent: Boolean) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth().padding(vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            if (allowed) DsIcons.Check else DsIcons.Close,
            null,
            tint = if (allowed) (if (accent) tokens.done else tokens.fg3) else tokens.failed,
            modifier = Modifier.size(AgentFlowComponentSize.iconLg),
        )
        Text(label, style = MaterialTheme.typography.bodyLarge, color = tokens.fg, modifier = Modifier.weight(1f))
        if (trailing != null) {
            Text(trailing, style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
        }
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.tabs(ongoingText: String) {
    item { ScreenTitle("탭 탐색") }
    item { SectionLabel("선택 상태") }
    items(TopLevelTab.entries.size) { index ->
        var selected by rememberSaveable { mutableStateOf(TopLevelTab.entries[index]) }
        ShellNavigation(
            state = ShellUiState(selected, pendingConfirmCount = 0),
            onAction = { if (it is ShellAction.SelectTab) selected = it.tab },
        )
    }
    item { SectionLabel("고정 알림") }
    item { DsCard { Text(ongoingText, style = MaterialTheme.typography.bodyLarge, color = AgentFlowTokens.colors.fg) } }
}

private fun androidx.compose.foundation.lazy.LazyListScope.badges() {
    item { ScreenTitle("상태 배지") }
    item {
        Text(
            "데스크톱과 같은 어휘, 같은 글리프, 같은 라벨입니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = AgentFlowTokens.colors.fg2,
        )
    }
    item { SectionLabel("상태 배지 ${CardState.entries.size}종") }
    items(CardState.entries.size) { index ->
        val state = CardState.entries[index]
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            CardStateBadge(state)
            Text(state.name, style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = AgentFlowTokens.colors.fg3)
        }
    }
    item { SectionLabel("색을 지워도") }
    item {
        val tokens = AgentFlowTokens.colors
        FlowRow(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            CardState.entries.forEach { state ->
                Row(
                    modifier = Modifier
                        .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.pill))
                        .border(AgentFlowBorder.hairline, tokens.line2, RoundedCornerShape(AgentFlowRadius.pill))
                        .padding(start = AgentFlowSpacing.s2u, end = AgentFlowSpacing.s2_5u, top = AgentFlowSpacing.s1u, bottom = AgentFlowSpacing.s1u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp5),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StatusGlyphIcon(glyph = state.glyph, color = tokens.fg2, size = AgentFlowSpacing.s3_5u)
                    Text(state.labelKo, style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                }
            }
        }
    }
    item { SectionLabel("대기 사유") }
    items(WaitingKind.entries.size) { index ->
        val kind = WaitingKind.entries[index]
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            WaitingKindChip(kind)
            Text(kind.wire, style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = AgentFlowTokens.colors.fg3)
        }
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.buttons() {
    item { ScreenTitle("버튼·결과 코드") }
    item { StatusPill("낙관적 표시 금지", StatusTone.NEEDS) }
    item {
        Text(
            "모바일은 네트워크 왕복이 끼므로 이 상태가 데스크톱보다 자주 보입니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = AgentFlowTokens.colors.fg2,
        )
    }
    item { PhasedActionButton("승인", ButtonPhase.IDLE, {}, Modifier.fillMaxWidth()) }
    item { PhasedActionButton("승인", ButtonPhase.SUBMITTING, {}, Modifier.fillMaxWidth()) }
    item { PhasedActionButton("승인", ButtonPhase.WAITING_SNAPSHOT, {}, Modifier.fillMaxWidth()) }
    item { StatusPill("잠시 바쁨 · 잠시 후 다시", StatusTone.REFUSAL) }
    item { SectionLabel("종료 코드") }
    item {
        val tokens = AgentFlowTokens.colors
        DsCard {
            AfExitCode.entries.forEach { code ->
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                    Text(
                        code.code.toString(),
                        style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.accessibleToneTextColor(code.tone),
                        modifier = Modifier.width(AgentFlowSpacing.s7u - AgentFlowSpacing.s1u),
                    )
                    Text(code.labelKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                }
            }
        }
    }
    item { SectionLabel("스낵바") }
    item { SnackbarSurface("접수했습니다", "취소", {}) }
}

private fun androidx.compose.foundation.lazy.LazyListScope.characters() {
    item { ScreenTitle("봇 캐릭터") }
    item {
        Text(
            "캐릭터 오른쪽 아래 점으로 봇의 상태를 표시합니다.",
            style = MaterialTheme.typography.bodyMedium,
            color = AgentFlowTokens.colors.fg2,
        )
    }
    item { SectionLabel("상태 ${BotCharacterState.entries.size}종") }
    item {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u),
        ) {
            BotCharacterState.entries.forEach { state ->
                Column(
                    modifier = Modifier.width(AgentFlowSpacing.s9u + AgentFlowSpacing.s6u),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    BotAvatar(seed = "reference-${state.name}", state = state, size = AgentFlowSpacing.s8u + AgentFlowSpacing.s4u, ground = AgentFlowTokens.colors.bg)
                    Text(state.labelKo, style = MaterialTheme.typography.labelMedium, color = AgentFlowTokens.colors.fg2)
                }
            }
        }
    }
    item { SectionLabel("16px 판독") }
    item {
        Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
            BotCharacterState.entries.forEach { state ->
                BotAvatar(seed = "reference-${state.name}", state = state, size = AgentFlowSpacing.s4u, ground = AgentFlowTokens.colors.bg)
            }
        }
    }
    item { SectionLabel("기본 아바타 ${BotIdentity.PRESET_COUNT}종") }
    item {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            repeat(BotIdentity.PRESET_COUNT) { index ->
                BotAvatar(seed = "preset:$index", state = BotCharacterState.IDLE, ground = AgentFlowTokens.colors.bg)
            }
        }
    }
}

private fun androidx.compose.foundation.lazy.LazyListScope.tokens() {
    item { ScreenTitle("토큰·탭 타깃") }
    item {
        Text(
            "최소 탭 48×48dp · 제스처 인디케이터 28dp. 인접 타깃 사이 8dp 이상.",
            style = MaterialTheme.typography.bodyMedium,
            color = AgentFlowTokens.colors.fg2,
        )
    }
    item {
        val t = AgentFlowTokens.colors
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u)) {
            SectionLabel("바탕 · 액션 · 브랜드")
            Swatches(
                listOf(
                    "--bg" to t.bg, "--sunk" to t.sunk, "--s1" to t.s1, "--s2" to t.s2, "--s3" to t.s3,
                    "action" to t.action, "ember" to t.ember, "diff-add" to t.diffAdd, "diff-del" to t.diffDel,
                ),
            )
            SectionLabel("상태색")
            Swatches(
                listOf(
                    "running" to t.running, "needs" to t.needs, "done" to t.done, "failed" to t.failed, "idle" to t.idle,
                    "refusal" to t.refusal, "sealed" to t.sealed, "human" to t.human, "merged" to t.merged, "taint" to t.taint,
                ),
            )
            SectionLabel("에이전트 식별 램프")
            Swatches(
                listOf(
                    "agent-1" to t.agent1, "agent-2" to t.agent2, "agent-3" to t.agent3, "agent-4" to t.agent4,
                    "agent-5" to t.agent5, "agent-6" to t.agent6, "agent-7" to t.agent7,
                ),
            )
            SectionLabel("안전 영역")
            val config = LocalConfiguration.current
            val density = LocalDensity.current
            val top = with(density) { WindowInsets.statusBars.getTop(this).toDp() }
            val bottom = with(density) { WindowInsets.navigationBars.getBottom(this).toDp() }
            DsCard {
                InfoRow("화면", "${config.screenWidthDp} × ${config.screenHeightDp}")
                InfoRow("상단", "${top.value.toInt()}dp")
                InfoRow("하단", "${bottom.value.toInt()}dp")
            }
        }
    }
}

@Composable
private fun InfoRow(label: String, value: String) {
    val tokens = AgentFlowTokens.colors
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        Text(value, style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg)
    }
}

@Composable
private fun Swatches(items: List<Pair<String, Color>>) {
    val tokens = AgentFlowTokens.colors
    FlowRow(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
        items.forEach { (name, color) ->
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                Box(
                    Modifier
                        .size(AgentFlowSpacing.s8u)
                        .background(color, RoundedCornerShape(AgentFlowRadius.md))
                        .border(AgentFlowBorder.hairline, tokens.line2, RoundedCornerShape(AgentFlowRadius.md)),
                )
                Text(name, style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
            }
        }
    }
}
