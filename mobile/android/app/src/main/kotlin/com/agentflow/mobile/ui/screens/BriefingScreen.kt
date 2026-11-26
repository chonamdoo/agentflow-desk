package com.agentflow.mobile.ui.screens

import android.app.Activity
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BriefingSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun BriefingScreen(
    home: HomeUiState,
    state: BriefingUiState,
    unreadCount: Int,
    pendingConfirmCount: Int,
    estopActive: Boolean,
    nowMs: Long,
    onEdit: (String) -> Unit,
    onSend: (String?) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenPairing: () -> Unit,
    onOpenApprovals: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val snapshot = home.snapshot
    val sessionId = snapshot?.orchestratorSessionId
    val voice = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == Activity.RESULT_OK) {
            result.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let(onEdit)
        }
    }
    ScreenList(modifier = modifier) {
        item {
            BoardHeader(
                unreadCount = unreadCount,
                estopActive = estopActive,
                onOpenSettings = onOpenSettings,
                onOpenNotifications = onOpenNotifications,
                onOpenHalt = onOpenHalt,
            )
        }
        item { ScreenTitle("홈", subtitle = "지금 상태를 한눈에 보고 바로 지시를 보냅니다.") }
        if (home.activeHost == null) {
            item {
                NoticeBox(
                    title = "데스크톱에 연결돼 있지 않습니다",
                    body = "데스크톱의 QR로 이 기기를 연결하면 홈과 확인 목록이 열립니다.",
                )
            }
            item { PrimaryActionButton("기기 연결", onOpenPairing, Modifier.fillMaxWidth()) }
            return@ScreenList
        }
        if (snapshot == null) {
            item { Text("불러오는 중", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3) }
            return@ScreenList
        }
        if (pendingConfirmCount > 0) {
            item {
                DsCard(onClick = onOpenApprovals) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("확인 필요 ${pendingConfirmCount}건", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        CardStateBadge(CardState.NEEDS_YOU)
                    }
                    Text(
                        "지금 결정이 필요한 승인·질문·머지 항목을 바로 처리할 수 있습니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                    SecondaryActionButton("확인 열기", onOpenApprovals, Modifier.fillMaxWidth())
                }
            }
        }
        item { SectionLabel("지금 상태") }
        item {
            DsCard {
                BriefingSummary.lines(snapshot.boardCards, snapshot.approvals, nowMs).forEach {
                    Text(it, style = MaterialTheme.typography.bodyLarge, color = tokens.fg)
                }
                Text(
                    "앱이 최신 상태에서 직접 집계한 값입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
        item { SectionLabel("바로 지시") }
        if (sessionId == null) {
            item {
                NoticeBox(
                    "지시를 받을 홈 대화가 열려 있지 않습니다",
                    "데스크톱에서 AgentFlow를 켜면 여기서 바로 지시할 수 있습니다.",
                    tone = NoticeTone.WARN,
                )
            }
        } else {
            item {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = state.input,
                        onValueChange = onEdit,
                        placeholder = { Text("작업 지시를 입력하세요") },
                        modifier = Modifier.weight(1f),
                        minLines = 2,
                    )
                    IconButton(
                        onClick = {
                            voice.launch(
                                Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                                    .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                                    .putExtra(RecognizerIntent.EXTRA_LANGUAGE, "ko-KR"),
                            )
                        },
                        modifier = Modifier.size(48.dp),
                    ) { Icon(Icons.Outlined.Mic, contentDescription = "음성으로 입력", tint = tokens.fg2) }
                }
            }
            item {
                PrimaryActionButton(
                    label = if (state.isSending) "보내는 중" else "지시 보내기",
                    onClick = { onSend(sessionId) },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = BriefingReducer.canSend(state, sessionId),
                )
            }
            state.resultMessage?.let {
                item {
                    NoticeBox(
                        title = it,
                        body = "",
                        tone = if (state.resultIsError) NoticeTone.DANGER else NoticeTone.INFO,
                        icon = if (state.resultIsError) null else DsIcons.CheckCircle,
                        emphasized = state.resultIsError,
                    )
                }
            }
        }
        item {
            NoticeBox(
                title = "음성은 지시만 됩니다",
                body = "음성으로는 작업 지시만 할 수 있습니다. 승인·거절·정지 해제는 화면에서 직접 눌러야 합니다.",
                emphasized = false,
            )
        }
    }
}
