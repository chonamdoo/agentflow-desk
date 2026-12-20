package com.agentflow.mobile.core.designsystem.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.vector.ImageVector
import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacyTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.designsystem.theme.AgentFlowWorkingCardMetrics
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSilhouette
import kotlin.math.roundToLong

const val WORKING_LATE_THRESHOLD_MS: Long = 20_000L
const val WORKING_ROOM_WAITING_ALPHA: Float = 0.62f
const val WORKING_SKIPPED_STEP_ALPHA: Float = 0.5f

enum class WorkingStage(
    val labelKo: String,
    val heartbeatLabelKo: String?,
) {
    WAITING("대기 중", null),
    THINKING("생각 중", "생각 중…"),
    USING_TOOL("도구 쓰는 중", "작업 중…"),
    WRITING("글 쓰는 중", "쓰는 중…"),
    DONE("완료", null),
}

enum class WorkingStatus {
    RUNNING,
    LATE,
    STOPPED,
    FAILED,
    DONE,
}

enum class WorkingStepKind {
    THINKING,
    FILE_READ,
    COMMAND,
    GENERIC,
}

enum class WorkingStepState {
    RUNNING,
    DONE,
    SKIPPED,
    FAILED,
}

enum class WorkingNoteKind {
    WARN,
    BAD,
    INFO,
}

@Immutable
data class WorkingBotSubject(
    val displayName: String,
    val silhouette: BotSilhouette,
    val hueSlot: AgentHueSlot,
    val preset: Int? = null,
) {
    companion object {
        fun fromSeed(displayName: String, seed: String): WorkingBotSubject {
            val identity = BotIdentity.of(seed)
            return WorkingBotSubject(
                displayName = displayName,
                silhouette = identity.silhouette,
                hueSlot = identity.hue,
                preset = identity.preset,
            )
        }
    }
}

@Immutable
data class WorkingStep(
    val id: String,
    val kind: WorkingStepKind,
    val label: String,
    val detail: String = "",
    val state: WorkingStepState = WorkingStepState.DONE,
)

@Immutable
data class WorkingNote(
    val kind: WorkingNoteKind,
    val leadBold: String = "",
    val body: String,
)

@Immutable
data class WorkingFileRead(
    val path: String,
    val lineCount: Int? = null,
)

@Immutable
data class WorkingTimeSplit(
    val thinkingMs: Long = 0L,
    val commandMs: Long = 0L,
    val writingMs: Long = 0L,
) {
    val totalMs: Long
        get() = thinkingMs.coerceAtLeast(0L) + commandMs.coerceAtLeast(0L) + writingMs.coerceAtLeast(0L)

    val hasAny: Boolean
        get() = totalMs > 0L
}

@Immutable
data class WorkingDetails(
    val fullCommand: String? = null,
    val readFiles: List<WorkingFileRead> = emptyList(),
    val timeSplit: WorkingTimeSplit? = null,
) {
    val hasContent: Boolean
        get() = !fullCommand.isNullOrBlank() || readFiles.isNotEmpty() || timeSplit?.hasAny == true
}

@Immutable
data class WorkingCardModel(
    val id: String,
    val bot: WorkingBotSubject? = null,
    val plain: Boolean = bot == null,
    val stage: WorkingStage = WorkingStage.THINKING,
    val status: WorkingStatus = WorkingStatus.RUNNING,
    val elapsedMs: Long = 0L,
    val steps: List<WorkingStep> = emptyList(),
    val streamingText: String? = null,
    val note: WorkingNote? = null,
    val doneSummary: String? = null,
    val details: WorkingDetails? = null,
    val isWaiting: Boolean = stage == WorkingStage.WAITING,
    val liveHeartbeatLabel: String? = null,
) {
    val isBotHeader: Boolean
        get() = !plain && bot != null

    val isActive: Boolean
        get() = !isWaiting && (status == WorkingStatus.RUNNING || status == WorkingStatus.LATE) && stage != WorkingStage.DONE

    val resolvedHeartbeatLabel: String?
        get() = liveHeartbeatLabel?.trim()?.takeIf { it.isNotEmpty() } ?: stage.heartbeatLabelKo

    val showsLiveHeartbeat: Boolean
        get() = !isWaiting && status == WorkingStatus.RUNNING && resolvedHeartbeatLabel != null

    val hasExpandableDetails: Boolean
        get() = status == WorkingStatus.DONE && (steps.isNotEmpty() || details?.hasContent == true)

    val botCharacterState: BotCharacterState
        get() = WorkingCardStyle.botCharacterStateFor(status, isWaiting)
}

object WorkingElapsedFormatter {
    fun format(elapsedMs: Long, completed: Boolean = false): String {
        val clamped = elapsedMs.coerceAtLeast(0L)
        if (clamped >= 60_000L) {
            val totalSeconds = clamped / 1000L
            val minutes = totalSeconds / 60L
            val seconds = totalSeconds % 60L
            return "$minutes:${seconds.toString().padStart(2, '0')}"
        }
        if (completed) {
            val tenths = (clamped / 100.0).roundToLong()
            val whole = tenths / 10L
            val frac = tenths % 10L
            return if (frac == 0L) "${whole}초" else "${whole}.${frac}초"
        }
        return "${clamped / 1000L}초"
    }
}

object WorkingCopy {
    const val STATUS_WORKING = "작업 중"
    const val STATUS_WAITING = "대기 중"
    const val STATUS_LATE = "응답이 늦습니다"
    const val STATUS_STOPPED = "사람이 멈췄습니다"
    const val STATUS_FAILED = "멈춤 — 명령이 실패했습니다"
    const val STATUS_DONE = "완료"

    const val ACTION_STOP = "멈추기"
    const val ACTION_STOP_TWO = "둘 다 멈추기"
    const val ACTION_STOP_ALL = "모두 멈추기"
    const val ACTION_RETRY = "다시 하기"
    const val ACTION_DETAILS = "세부 보기"
    const val ACTION_COLLAPSE = "접기"
    const val ACTION_COPY = "복사"

    const val DETAIL_COMMAND_HEADER = "실행한 명령 — 전체"
    const val STEP_DEFAULT_THINKING = "무엇을 할지 고르는 중"
    const val STEP_DEFAULT_FALLBACK = "작업 단계 실행 중"

    val FORBIDDEN_ABSTRACT_COPY: List<String> = listOf("처리 중", "로딩 중", "잠시만요")
    val FORBIDDEN_BRAND_AND_JARGON: List<String> = listOf("CodeDen", "E-Stop", "비상정지", "L0", "L1", "L2", "L3")

    fun statusLabel(
        status: WorkingStatus,
        stage: WorkingStage,
        doneSummary: String? = null,
        isWaiting: Boolean = stage == WorkingStage.WAITING,
    ): String = when {
        status == WorkingStatus.DONE -> doneSummary?.takeIf { it.isNotBlank() } ?: STATUS_DONE
        status == WorkingStatus.LATE -> STATUS_LATE
        status == WorkingStatus.STOPPED -> STATUS_STOPPED
        status == WorkingStatus.FAILED -> STATUS_FAILED
        isWaiting -> STATUS_WAITING
        else -> STATUS_WORKING
    }

    fun doneSummary(commandCount: Int = 0, fileCount: Int = 0): String {
        val parts = buildList {
            add(STATUS_DONE)
            if (commandCount > 0) add("명령 ${commandCount}개")
            if (fileCount > 0) add("파일 ${fileCount}개")
        }
        return parts.joinToString(" · ")
    }

    fun roomActiveCountLabel(activeCount: Int): String = "${activeCount.coerceAtLeast(0)}명이 답하는 중"

    fun roomStopLabel(activeCount: Int): String = when {
        activeCount <= 1 -> ACTION_STOP
        activeCount == 2 -> ACTION_STOP_TWO
        else -> ACTION_STOP_ALL
    }

    fun readFilesHeader(fileCount: Int): String = "읽은 파일 ${fileCount}개"

    fun timeSplitHeader(elapsedLabel: String): String = "${elapsedLabel}가 어디에 쓰였나"

    fun lateNote(silentSeconds: Long = WORKING_LATE_THRESHOLD_MS / 1000L): WorkingNote = WorkingNote(
        kind = WorkingNoteKind.WARN,
        leadBold = "${silentSeconds.coerceAtLeast(1L)}초째 아무 소식이 없습니다.",
        body = "명령이 뭔가를 기다리고 있을 수 있습니다. 멈추면 여기까지 한 것은 그대로 남습니다.",
    )

    fun sanitizeStepLabel(raw: String, fallback: String = STEP_DEFAULT_FALLBACK): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return fallback
        if (FORBIDDEN_ABSTRACT_COPY.any { trimmed.contains(it) }) return fallback
        return trimmed
    }
}

object WorkingCardStyle {
    fun botCharacterStateFor(status: WorkingStatus, isWaiting: Boolean = false): BotCharacterState = when {
        status == WorkingStatus.FAILED -> BotCharacterState.BLOCKED
        status == WorkingStatus.DONE || isWaiting -> BotCharacterState.IDLE
        else -> BotCharacterState.WORKING
    }

    fun headerBackground(tokens: AgentFlowColors, status: WorkingStatus): Color = when (status) {
        WorkingStatus.LATE -> tokens.needs.copy(alpha = 0.10f).compositeOver(tokens.s1)
        WorkingStatus.FAILED -> tokens.failed.copy(alpha = 0.10f).compositeOver(tokens.s1)
        WorkingStatus.DONE -> tokens.sunk
        WorkingStatus.RUNNING, WorkingStatus.STOPPED -> tokens.s1
    }

    fun headerBottomDivider(tokens: AgentFlowColors, status: WorkingStatus): Color? = when (status) {
        WorkingStatus.LATE -> tokens.needs.copy(alpha = 0.28f)
        WorkingStatus.FAILED -> tokens.failed.copy(alpha = 0.28f)
        else -> null
    }

    fun elapsedTextColor(tokens: AgentFlowColors, status: WorkingStatus, plain: Boolean): Color = when {
        status == WorkingStatus.LATE -> tokens.needs
        plain -> tokens.fg2
        else -> tokens.fg3
    }

    fun statusTextColor(tokens: AgentFlowColors, status: WorkingStatus): Color = when (status) {
        WorkingStatus.LATE -> tokens.needs
        WorkingStatus.STOPPED -> tokens.fg3
        WorkingStatus.FAILED -> tokens.failed
        WorkingStatus.RUNNING, WorkingStatus.DONE -> tokens.fg2
    }

    fun noteIconTint(tokens: AgentFlowColors, kind: WorkingNoteKind): Color = when (kind) {
        WorkingNoteKind.WARN -> tokens.needs
        WorkingNoteKind.BAD -> tokens.failed
        WorkingNoteKind.INFO -> tokens.fg4
    }
}

/**
 * In-place working status block matching `ds-working.html`.
 * Always displays elapsed time, concrete step rows, live heartbeat while active,
 * and collapses in place on completion with an inline detail drawer.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun WorkingCard(
    model: WorkingCardModel,
    modifier: Modifier = Modifier,
    initialExpanded: Boolean = false,
    fillWidth: Boolean = false,
    onStop: (() -> Unit)? = null,
    onRetry: (() -> Unit)? = null,
    onCopyCommand: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    var expanded by rememberSaveable(model.id) { mutableStateOf(initialExpanded) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val headerBg = WorkingCardStyle.headerBackground(tokens, model.status)
    val headerDivider = WorkingCardStyle.headerBottomDivider(tokens, model.status)
    val elapsedLabel = WorkingElapsedFormatter.format(
        elapsedMs = model.elapsedMs,
        completed = model.status == WorkingStatus.DONE,
    )
    val statusText = WorkingCopy.statusLabel(
        status = model.status,
        stage = model.stage,
        doneSummary = model.doneSummary,
        isWaiting = model.isWaiting,
    )
    val showStepsInline = model.steps.isNotEmpty() && (model.status != WorkingStatus.DONE || expanded)

    Column(
        modifier = modifier
            .then(if (fillWidth) Modifier.fillMaxWidth() else Modifier.fillMaxWidth().widthIn(max = 620.dp))
            .alpha(if (model.isWaiting) WORKING_ROOM_WAITING_ALPHA else 1f)
            .clip(shape)
            .background(tokens.s1, shape)
            .innerTopHighlight(highlightColor = tokens.hl, shape = shape, borderColor = tokens.line),
    ) {
        Column(modifier = Modifier.fillMaxWidth().background(headerBg)) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowWorkingCardMetrics.horizontalInset, vertical = AgentFlowSpacing.s2_5u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowWorkingCardMetrics.headerGap),
            ) {
                if (model.isBotHeader && model.bot != null) {
                    BotCharacter(
                        state = model.botCharacterState,
                        silhouette = model.bot.silhouette,
                        hueSlot = model.bot.hueSlot,
                        preset = model.bot.preset,
                        groundColor = headerBg,
                        size = 26.dp,
                    )
                }
                FlowRow(
                    modifier = Modifier.weight(1f),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp7),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    if (model.isBotHeader && model.bot != null) {
                        Text(
                            text = model.bot.displayName,
                            style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                            color = tokens.fg,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (model.status == WorkingStatus.DONE) {
                        Icon(
                            imageVector = DsIcons.Check,
                            contentDescription = null,
                            tint = tokens.done,
                            modifier = Modifier.size(15.dp),
                        )
                    } else if (model.isBotHeader) {
                        Text(
                            text = "·",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg4,
                        )
                    }
                    Text(
                        text = elapsedLabel,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontFamily = FontFamily.Monospace,
                            fontWeight = if (model.plain) FontWeight.SemiBold else FontWeight.Medium,
                        ),
                        color = WorkingCardStyle.elapsedTextColor(tokens, model.status, model.plain),
                        maxLines = 1,
                        softWrap = false,
                    )
                    Text(
                        text = statusText,
                        style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = WorkingCardStyle.statusTextColor(tokens, model.status),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                WorkingHeaderAction(
                    model = model,
                    expanded = expanded,
                    onToggleExpanded = { expanded = !expanded },
                    onStop = onStop,
                    onRetry = onRetry,
                )
            }
            if (headerDivider != null) {
                HorizontalDivider(thickness = 1.dp, color = headerDivider)
            }
        }

        if (showStepsInline) {
            WorkingStepsList(steps = model.steps)
        }

        if (model.stage == WorkingStage.WRITING && !model.streamingText.isNullOrBlank() && model.status != WorkingStatus.DONE) {
            HorizontalDivider(thickness = 1.dp, color = tokens.line)
            WorkingStreamingProse(text = model.streamingText)
        }

        if (model.showsLiveHeartbeat) {
            model.resolvedHeartbeatLabel?.let { heartbeatLabel ->
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowWorkingCardMetrics.horizontalInset, vertical = AgentFlowWorkingCardMetrics.compactVerticalInset),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                ) {
                    WorkingSpinnerRing(size = 14.dp)
                    Text(
                        text = heartbeatLabel,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }

        model.note?.let { note ->
            HorizontalDivider(thickness = 1.dp, color = tokens.line)
            WorkingNoteRow(note = note)
        }

        AnimatedVisibility(
            visible = model.status == WorkingStatus.DONE && expanded && model.details?.hasContent == true,
            enter = expandVertically(),
            exit = shrinkVertically(),
        ) {
            model.details?.let { details ->
                Column(modifier = Modifier.fillMaxWidth()) {
                    HorizontalDivider(thickness = 1.dp, color = tokens.line)
                    WorkingDetailDrawer(
                        details = details,
                        elapsedLabel = elapsedLabel,
                        onCopyCommand = { cmd ->
                            if (onCopyCommand != null) {
                                onCopyCommand(cmd)
                            } else {
                                context.getSystemService(ClipboardManager::class.java)
                                    ?.setPrimaryClip(ClipData.newPlainText("command", cmd))
                            }
                        },
                    )
                }
            }
        }
    }
}

/**
 * Multi-bot room concurrent working container matching `.wk-room` in `ds-working.html`.
 * Preserves ask-order without reordering completed bots to the top.
 */
@Composable
fun WorkingRoomStack(
    roomName: String,
    items: List<WorkingCardModel>,
    modifier: Modifier = Modifier,
    onStopAll: (() -> Unit)? = null,
    onStopBot: ((String) -> Unit)? = null,
    onRetryBot: ((String) -> Unit)? = null,
    onCopyCommand: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.xl)
    val activeCount = items.count { it.isActive }
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.sunk, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(tokens.s1)
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            Text(
                text = roomName,
                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (activeCount > 0) {
                Row(
                    modifier = Modifier
                        .background(tokens.running.copy(alpha = 0.13f), pillShape)
                        .border(AgentFlowBorder.hairline, tokens.running.copy(alpha = 0.38f), pillShape)
                        .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowLegacySpacing.dp3),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    WorkingSpinnerRing(size = 12.dp)
                    Text(
                        text = WorkingCopy.roomActiveCountLabel(activeCount),
                        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Default),
                        color = tokens.running,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
            Spacer(modifier = Modifier.weight(1f))
            if (activeCount > 0 && onStopAll != null) {
                WorkingCompactButton(
                    label = WorkingCopy.roomStopLabel(activeCount),
                    icon = DsIcons.Stop,
                    danger = false,
                    onClick = onStopAll,
                )
            }
        }
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(AgentFlowSpacing.s4u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u),
        ) {
            items.forEach { item ->
                WorkingCard(
                    model = item,
                    fillWidth = true,
                    onStop = onStopBot?.let { cb -> { cb(item.id) } },
                    onRetry = onRetryBot?.let { cb -> { cb(item.id) } },
                    onCopyCommand = onCopyCommand,
                )
            }
        }
    }
}

@Composable
private fun WorkingHeaderAction(
    model: WorkingCardModel,
    expanded: Boolean,
    onToggleExpanded: () -> Unit,
    onStop: (() -> Unit)?,
    onRetry: (() -> Unit)?,
) {
    when (model.status) {
        WorkingStatus.RUNNING -> if (!model.isWaiting && onStop != null) {
            WorkingCompactButton(
                label = WorkingCopy.ACTION_STOP,
                icon = DsIcons.Stop,
                danger = false,
                onClick = onStop,
            )
        }
        WorkingStatus.LATE -> if (onStop != null) {
            WorkingCompactButton(
                label = WorkingCopy.ACTION_STOP,
                icon = DsIcons.Stop,
                danger = true,
                onClick = onStop,
            )
        }
        WorkingStatus.STOPPED, WorkingStatus.FAILED -> if (onRetry != null) {
            WorkingCompactButton(
                label = WorkingCopy.ACTION_RETRY,
                icon = DsIcons.Retry,
                danger = false,
                onClick = onRetry,
            )
        }
        WorkingStatus.DONE -> if (model.hasExpandableDetails) {
            WorkingCompactButton(
                label = if (expanded) WorkingCopy.ACTION_COLLAPSE else WorkingCopy.ACTION_DETAILS,
                icon = if (expanded) DsIcons.ChevronUp else DsIcons.ChevronDown,
                danger = false,
                onClick = onToggleExpanded,
            )
        }
    }
}

@Composable
private fun WorkingCompactButton(
    label: String,
    icon: ImageVector,
    danger: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val bgColor = if (danger) tokens.failed.copy(alpha = 0.14f) else tokens.s2
    val borderColor = if (danger) tokens.failed.copy(alpha = 0.38f) else tokens.line2
    val contentColor = if (danger) tokens.failed else tokens.fg

    Box(
        modifier = modifier
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 30.dp)
                .clip(pillShape)
                .background(bgColor, pillShape)
                .let { base ->
                    if (danger) {
                        base.border(AgentFlowBorder.hairline, borderColor, pillShape)
                    } else {
                        base.innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = borderColor)
                    }
                }
                .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp5),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = contentColor,
                modifier = Modifier.size(13.dp),
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                color = contentColor,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun WorkingStepsList(steps: List<WorkingStep>) {
    val tokens = AgentFlowTokens.colors
    Column(modifier = Modifier.fillMaxWidth()) {
        steps.forEach { step ->
            HorizontalDivider(thickness = 1.dp, color = tokens.line)
            val isRunning = step.state == WorkingStepState.RUNNING
            val isSkipped = step.state == WorkingStepState.SKIPPED
            val iconVector = if (isRunning) {
                DsIcons.Spinner
            } else {
                when (step.kind) {
                    WorkingStepKind.THINKING -> DsIcons.TabBriefing
                    WorkingStepKind.FILE_READ -> DsIcons.Folder
                    WorkingStepKind.COMMAND -> DsIcons.Terminal
                    WorkingStepKind.GENERIC -> DsIcons.Spinner
                }
            }
            val iconTint = if (isRunning) tokens.running else tokens.fg4
            val labelColor = if (isRunning) tokens.fg else tokens.fg2
            val labelWeight = if (isRunning) FontWeight.SemiBold else FontWeight.Medium

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .alpha(if (isSkipped) WORKING_SKIPPED_STEP_ALPHA else 1f)
                    .padding(horizontal = AgentFlowWorkingCardMetrics.horizontalInset, vertical = AgentFlowSpacing.s2_5u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            ) {
                Icon(
                    imageVector = iconVector,
                    contentDescription = null,
                    tint = iconTint,
                    modifier = Modifier.size(15.dp),
                )
                Text(
                    text = WorkingCopy.sanitizeStepLabel(step.label),
                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = labelWeight),
                    color = labelColor,
                    maxLines = 1,
                    softWrap = false,
                )
                if (step.detail.isNotBlank()) {
                    Text(
                        text = step.detail,
                        style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg4,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                } else {
                    Spacer(modifier = Modifier.weight(1f))
                }
                if (step.state == WorkingStepState.DONE) {
                    Icon(
                        imageVector = DsIcons.Check,
                        contentDescription = null,
                        tint = tokens.done,
                        modifier = Modifier.size(14.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun WorkingStreamingProse(text: String) {
    val tokens = AgentFlowTokens.colors
    val caretId = "wk-caret"
    val annotated = buildAnnotatedString {
        append(text)
        append(" ")
        appendInlineContent(caretId, "|")
    }
    val inlineContent = mapOf(
        caretId to InlineTextContent(
            placeholder = Placeholder(
                width = 4.sp,
                height = 15.sp,
                placeholderVerticalAlign = PlaceholderVerticalAlign.TextCenter,
            ),
        ) {
            Box(
                modifier = Modifier
                    .width(2.dp)
                    .height(15.dp)
                    .background(tokens.ember, RoundedCornerShape(AgentFlowLegacyRadius.dp2)),
            )
        },
    )
    Text(
        text = annotated,
        inlineContent = inlineContent,
        style = MaterialTheme.typography.bodyMedium.copy(lineHeight = AgentFlowLegacyTypeScale.lh24),
        color = tokens.fg2,
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowWorkingCardMetrics.horizontalInset, vertical = AgentFlowWorkingCardMetrics.detailVerticalInset),
    )
}

@Composable
private fun WorkingNoteRow(note: WorkingNote) {
    val tokens = AgentFlowTokens.colors
    val icon = when (note.kind) {
        WorkingNoteKind.WARN -> DsIcons.Warning
        WorkingNoteKind.BAD -> DsIcons.Close
        WorkingNoteKind.INFO -> DsIcons.Info
    }
    val iconTint = WorkingCardStyle.noteIconTint(tokens, note.kind)
    val text = buildAnnotatedString {
        if (note.leadBold.isNotBlank()) {
            withStyle(SpanStyle(fontWeight = FontWeight.SemiBold, color = tokens.fg2)) {
                append(note.leadBold)
            }
            if (note.body.isNotBlank()) append(" ")
        }
        append(note.body)
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("working-note-row")
            .padding(horizontal = AgentFlowWorkingCardMetrics.horizontalInset, vertical = AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.Top,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = iconTint,
            modifier = Modifier
                .testTag("working-note-icon")
                .padding(top = AgentFlowLegacySpacing.dp1)
                .size(15.dp),
        )
        Text(
            text = text,
            style = MaterialTheme.typography.labelMedium.copy(
                fontWeight = FontWeight.Normal,
                lineHeight = AgentFlowLegacyTypeScale.lh18,
            ),
            color = tokens.fg3,
            modifier = Modifier
                .weight(1f)
                .testTag("working-note-text"),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WorkingDetailDrawer(
    details: WorkingDetails,
    elapsedLabel: String,
    onCopyCommand: (String) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowWorkingCardMetrics.horizontalInset, vertical = AgentFlowWorkingCardMetrics.detailVerticalInset),
        verticalArrangement = Arrangement.spacedBy(AgentFlowWorkingCardMetrics.detailVerticalInset),
    ) {
        details.fullCommand?.takeIf { it.isNotBlank() }?.let { command ->
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp7)) {
                WorkingDetailLabel(WorkingCopy.DETAIL_COMMAND_HEADER)
                val cmdShape = RoundedCornerShape(AgentFlowRadius.md)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(cmdShape)
                        .background(tokens.sunk, cmdShape)
                        .border(AgentFlowBorder.hairline, tokens.line, cmdShape)
                        .padding(horizontal = AgentFlowLegacySpacing.dp13, vertical = AgentFlowLegacySpacing.dp11),
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                ) {
                    Text(
                        text = command,
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontFamily = FontFamily.Monospace,
                            lineHeight = AgentFlowTypeScale.xs2LineHeight,
                        ),
                        color = tokens.fg2,
                        modifier = Modifier.weight(1f),
                    )
                    WorkingCompactButton(
                        label = WorkingCopy.ACTION_COPY,
                        icon = DsIcons.Copy,
                        danger = false,
                        onClick = { onCopyCommand(command) },
                    )
                }
            }
        }

        if (details.readFiles.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp7)) {
                WorkingDetailLabel(WorkingCopy.readFilesHeader(details.readFiles.size))
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                    details.readFiles.forEach { file ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp9),
                        ) {
                            Icon(
                                imageVector = DsIcons.Folder,
                                contentDescription = null,
                                tint = tokens.fg4,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = file.path,
                                style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                color = tokens.fg3,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            file.lineCount?.let { count ->
                                Text(
                                    text = "${count}줄",
                                    style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                                    color = tokens.fg4,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }
            }
        }

        details.timeSplit?.takeIf { it.hasAny }?.let { split ->
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowLegacySpacing.dp7)) {
                WorkingDetailLabel(WorkingCopy.timeSplitHeader(elapsedLabel))
                val barShape = RoundedCornerShape(AgentFlowRadius.sm)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(7.dp)
                        .clip(barShape),
                ) {
                    if (split.thinkingMs > 0L) {
                        Box(
                            modifier = Modifier
                                .weight(split.thinkingMs.toFloat())
                                .fillMaxHeight()
                                .background(tokens.agent2),
                        )
                    }
                    if (split.commandMs > 0L) {
                        Box(
                            modifier = Modifier
                                .weight(split.commandMs.toFloat())
                                .fillMaxHeight()
                                .background(tokens.agent5),
                        )
                    }
                    if (split.writingMs > 0L) {
                        Box(
                            modifier = Modifier
                                .weight(split.writingMs.toFloat())
                                .fillMaxHeight()
                                .background(tokens.ember),
                        )
                    }
                }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3_5u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    if (split.thinkingMs > 0L) {
                        WorkingLegendItem(
                            color = tokens.agent2,
                            label = "생각 ${WorkingElapsedFormatter.format(split.thinkingMs, completed = true)}",
                        )
                    }
                    if (split.commandMs > 0L) {
                        WorkingLegendItem(
                            color = tokens.agent5,
                            label = "명령 ${WorkingElapsedFormatter.format(split.commandMs, completed = true)}",
                        )
                    }
                    if (split.writingMs > 0L) {
                        WorkingLegendItem(
                            color = tokens.ember,
                            label = "쓰기 ${WorkingElapsedFormatter.format(split.writingMs, completed = true)}",
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun WorkingDetailLabel(text: String) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall.copy(
            fontFamily = FontFamily.Default,
            fontWeight = FontWeight.Bold,
            letterSpacing = 0.8.sp,
        ),
        color = AgentFlowTokens.colors.fg4,
    )
}

@Composable
private fun WorkingLegendItem(color: Color, label: String) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Box(
            modifier = Modifier
                .size(8.dp)
                .background(color, CircleShape),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Default),
            color = AgentFlowTokens.colors.fg4,
        )
    }
}

@Composable
private fun WorkingSpinnerRing(
    size: Dp = 14.dp,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val transition = rememberInfiniteTransition(label = "working-spinner")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 900, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "working-spinner-angle",
    )
    Canvas(modifier = modifier.size(size)) {
        val strokeWidth = (this.size.minDimension * 0.22f).coerceAtLeast(1.6.dp.toPx())
        rotate(degrees = angle) {
            drawCircle(
                brush = Brush.sweepGradient(
                    0.0f to tokens.running,
                    0.70f to Color.Transparent,
                    1.0f to Color.Transparent,
                ),
                radius = (this.size.minDimension - strokeWidth) / 2f,
                style = Stroke(width = strokeWidth, cap = StrokeCap.Round),
            )
        }
    }
}
