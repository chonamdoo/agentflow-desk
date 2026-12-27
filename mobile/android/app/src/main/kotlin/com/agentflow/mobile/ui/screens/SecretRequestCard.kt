package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SecretRequest
import com.agentflow.mobile.core.model.SecretRequestAnswer
import com.agentflow.mobile.core.model.SecretRequestCopy
import com.agentflow.mobile.core.model.SecretRequestField
import com.agentflow.mobile.core.model.SecretRequestLock
import com.agentflow.mobile.core.model.SecretRequestStatus
import com.agentflow.mobile.ui.components.hidesScrollToEnd
import com.agentflow.mobile.viewmodel.SecretRequestActions
import com.agentflow.mobile.viewmodel.SecretRequestChange
import com.agentflow.mobile.viewmodel.SecretRequestViewModel
import com.agentflow.mobile.viewmodel.SecretRequestsUiState
import kotlinx.coroutines.flow.Flow

@Stable
internal class SecretDrafts {
    private val values = mutableStateMapOf<Pair<String, String>, String>()

    fun value(requestId: String, field: String): String = values[requestId to field].orEmpty()

    fun edit(requestId: String, field: String, value: String) {
        values[requestId to field] = value
    }

    fun isComplete(request: SecretRequest): Boolean =
        request.fields.all { it.optional || value(request.requestId, it.name).isNotBlank() }

    fun take(request: SecretRequest): Map<String, String> {
        val taken = request.fields.mapNotNull { field ->
            value(request.requestId, field.name).takeIf { it.isNotBlank() }?.let { field.name to it }
        }.toMap()
        discard(request.requestId)
        return taken
    }

    fun discard(requestId: String) {
        values.keys.filter { it.first == requestId }.forEach(values::remove)
    }

    fun retain(requestIds: Set<String>) {
        values.keys.filter { it.first !in requestIds }.forEach(values::remove)
    }

    fun clear() = values.clear()

    val isEmpty: Boolean get() = values.isEmpty()
}

@Composable
internal fun rememberSecretDrafts(sessionId: String, acceptingRequestIds: Set<String>): SecretDrafts {
    val drafts = remember(sessionId) { SecretDrafts() }
    LaunchedEffect(drafts, acceptingRequestIds) { drafts.retain(acceptingRequestIds) }
    DisposableEffect(drafts) { onDispose { drafts.clear() } }
    return drafts
}

@Composable
internal fun FollowSecretRequests(
    host: HostProfile?,
    sessionId: String,
    changes: Flow<SecretRequestChange>,
    viewModel: SecretRequestViewModel,
) {
    LaunchedEffect(host, sessionId) {
        viewModel.bind(host, sessionId)
        changes.collect(viewModel::onChange)
    }
}

internal fun SecretRequestsUiState.waiting(): List<SecretRequest> = requests.filter { it.isPending }

internal fun SecretRequestsUiState.showsWaitingItem(): Boolean =
    waiting().any { it.hasDetails || lock != null || loadFailed }

@Composable
internal fun WaitingSecretRequests(
    state: SecretRequestsUiState,
    lock: SecretRequestLock?,
    canAnswer: Boolean,
    drafts: SecretDrafts,
    actions: SecretRequestActions,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s4u)) {
        val waiting = state.waiting()
        waiting.filter { it.hasDetails || lock != null }.forEach { request ->
            SecretRequestCard(
                request = request,
                drafts = drafts,
                onAnswer = { actions.onAnswer(request.requestId, it) },
                lock = lock,
                canAnswer = canAnswer && request.requestId !in state.answeringIds,
                error = state.answerErrors[request.requestId],
            )
        }
        if (state.loadFailed && lock == null && waiting.any { !it.hasDetails }) {
            NaraNote(
                title = SecretRequestCopy.LOAD_FAILED,
                actionLabel = "다시 시도",
                onAction = actions.onReload,
                isError = true,
                modifier = Modifier.testTag("secret-request-load-failed"),
            )
        }
    }
}

@Composable
internal fun SecretRequestCard(
    request: SecretRequest,
    drafts: SecretDrafts,
    onAnswer: (SecretRequestAnswer) -> Unit,
    modifier: Modifier = Modifier,
    lock: SecretRequestLock? = null,
    canAnswer: Boolean = true,
    error: String? = null,
) {
    if (!request.isPending) {
        SettledSecretRequest(request, error, modifier)
        return
    }
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .hidesScrollToEnd(true)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s4u)
            .testTag("secret-request-${request.requestId}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Icon(
                DsIcons.Lock,
                contentDescription = null,
                tint = tokens.fg3,
                modifier = Modifier.padding(top = AgentFlowSpacing.s0_5u).size(AgentFlowComponentSize.iconLg),
            )
            Text(
                request.label ?: "비밀 값 요청",
                style = MaterialTheme.typography.headlineSmall,
                color = tokens.fg,
                modifier = Modifier.weight(1f).semantics { heading() },
            )
        }
        if (lock != null) {
            SecretRequestText(lock.reason, Modifier.testTag("secret-request-lock-${request.requestId}"))
        } else {
            SecretRequestForm(request, drafts, canAnswer, error, onAnswer)
        }
    }
}

@Composable
private fun SecretRequestForm(
    request: SecretRequest,
    drafts: SecretDrafts,
    canAnswer: Boolean,
    error: String?,
    onAnswer: (SecretRequestAnswer) -> Unit,
) {
    SecureWindowWhileShown()
    val tokens = AgentFlowTokens.colors
    val canSave = canAnswer && drafts.isComplete(request)
    val save = {
        if (canAnswer && drafts.isComplete(request)) onAnswer(SecretRequestAnswer.Save(drafts.take(request)))
    }
    request.reason?.takeIf { it.isNotBlank() }?.let { SecretRequestText(it) }
    request.url?.let { SetupPageLink(it) }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        request.fields.forEachIndexed { index, field ->
            SecretField(
                requestId = request.requestId,
                field = field,
                value = drafts.value(request.requestId, field.name),
                onValueChange = { drafts.edit(request.requestId, field.name, it) },
                enabled = canAnswer,
                isLast = index == request.fields.lastIndex,
                onDone = save,
            )
        }
    }
    Text(
        "24시간 후 자동 만료 · 암호화 저장",
        style = MaterialTheme.typography.labelMedium,
        color = tokens.fg3,
    )
    if (error != null) {
        Text(
            error,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.failed,
            modifier = Modifier
                .testTag("secret-request-error-${request.requestId}")
                .semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        PrimaryActionButton(
            label = "보안 저장",
            onClick = save,
            enabled = canSave,
            modifier = Modifier.fillMaxWidth().testTag("secret-request-save-${request.requestId}"),
        )
        DeclineButton(
            enabled = canAnswer,
            onClick = {
                drafts.discard(request.requestId)
                onAnswer(SecretRequestAnswer.Decline)
            },
            modifier = Modifier.fillMaxWidth().testTag("secret-request-decline-${request.requestId}"),
        )
    }
}

@Composable
private fun SecretRequestText(text: String, modifier: Modifier = Modifier) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = AgentFlowTokens.colors.fg2, modifier = modifier)
}

@Composable
private fun DeclineButton(enabled: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.heightIn(min = AgentFlowComponentSize.controlLg),
        shape = RoundedCornerShape(AgentFlowRadius.md),
        border = BorderStroke(AgentFlowBorder.hairline, tokens.line),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = Color.Transparent,
            contentColor = tokens.fg3,
            disabledContainerColor = Color.Transparent,
            disabledContentColor = tokens.fg4,
        ),
    ) { Text("거절", style = MaterialTheme.typography.titleMedium) }
}

@Composable
private fun SetupPageLink(url: String) {
    val tokens = AgentFlowTokens.colors
    val uriHandler = LocalUriHandler.current
    val sheetController = LocalNaraSheetController.current
    var confirming by remember(url) { mutableStateOf(false) }
    val spec = NaraAlertSpec(
        title = "설정 페이지를 열까요?",
        body = "브라우저에서 $url 주소를 열어요.",
        confirmLabel = "열기",
        cancelLabel = "취소",
        onConfirm = {
            confirming = false
            runCatching { uriHandler.openUri(url) }
        },
        onDismiss = { confirming = false },
    )
    Row(
        modifier = Modifier
            .heightIn(min = AgentFlowComponentSize.controlLg)
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .clickable(role = Role.Button) { if (sheetController?.openAlert(spec) != true) confirming = true }
            .testTag("secret-request-link"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(DsIcons.Globe, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
        Text("설정 페이지 열기", style = MaterialTheme.typography.labelLarge, color = tokens.fg)
    }
    if (confirming) NaraAlert(spec = spec, onConfirm = spec.onConfirm, onDismiss = spec.onDismiss)
}

@Composable
private fun SecretField(
    requestId: String,
    field: SecretRequestField,
    value: String,
    onValueChange: (String) -> Unit,
    enabled: Boolean,
    isLast: Boolean,
    onDone: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    var revealed by remember(requestId, field.name) { mutableStateOf(false) }
    LaunchedEffect(value.isEmpty()) { if (value.isEmpty()) revealed = false }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        Text(
            if (field.optional) "${field.label} (선택)" else field.label,
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Normal),
            color = tokens.fg3,
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = AgentFlowComponentSize.controlLg)
                .clip(shape)
                .background(tokens.sunk, shape)
                .border(AgentFlowBorder.focus, if (focused) tokens.fg3 else Color.Transparent, shape),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                enabled = enabled,
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = if (enabled) tokens.fg else tokens.fg3),
                cursorBrush = SolidColor(tokens.ring),
                interactionSource = interactionSource,
                visualTransformation = if (field.secret && !revealed) PasswordVisualTransformation() else VisualTransformation.None,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    keyboardType = if (field.secret) KeyboardType.Password else KeyboardType.Text,
                    imeAction = if (isLast) ImeAction.Done else ImeAction.Next,
                ),
                keyboardActions = KeyboardActions(onDone = {
                    defaultKeyboardAction(ImeAction.Done)
                    onDone()
                }),
                modifier = Modifier
                    .weight(1f)
                    .testTag("secret-request-field-$requestId-${field.name}")
                    .semantics { contentDescription = field.label },
                decorationBox = { input ->
                    Box(
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        if (value.isEmpty() && field.placeholder != null) {
                            Text(
                                field.placeholder.orEmpty(),
                                style = MaterialTheme.typography.bodyLarge,
                                color = tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        input()
                    }
                },
            )
            if (field.secret) {
                Box(
                    modifier = Modifier
                        .size(AgentFlowComponentSize.controlLg)
                        .toggleable(value = revealed, enabled = enabled, role = Role.Button, onValueChange = { revealed = it })
                        .testTag("secret-request-reveal-$requestId-${field.name}")
                        .semantics { contentDescription = "${field.label} 보기" },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        if (revealed) DsIcons.EyeOff else DsIcons.Eye,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                }
            }
        }
    }
}

@Composable
internal fun SettledSecretRequest(request: SecretRequest, error: String?, modifier: Modifier = Modifier) {
    val text = request.status.settledText ?: return
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth().testTag("secret-request-settled-${request.requestId}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Row(
            modifier = Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                when (request.status) {
                    SecretRequestStatus.SAVED -> DsIcons.Check
                    SecretRequestStatus.DECLINED -> DsIcons.Close
                    SecretRequestStatus.CANCELLED -> DsIcons.Stop
                    SecretRequestStatus.TIMED_OUT, SecretRequestStatus.PENDING -> DsIcons.Bell
                },
                contentDescription = null,
                tint = if (request.status == SecretRequestStatus.SAVED) tokens.done else tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
            )
            Text(text, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
        if (error != null) {
            Text(
                error,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
                modifier = Modifier.testTag("secret-request-error-${request.requestId}"),
            )
        }
    }
}
