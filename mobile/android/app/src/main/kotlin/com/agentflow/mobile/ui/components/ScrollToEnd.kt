package com.agentflow.mobile.ui.components

import android.animation.ValueAnimator
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraMotionPaused
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDuration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import kotlinx.coroutines.currentCoroutineContext

internal object ScrollToEndMetrics {
    val revealDistance = 160.dp
    val hideDistance = 48.dp
    val minimumViewport = 160.dp
    val pillHeight = AgentFlowComponentSize.pillMd
    val touchHeight = AgentFlowComponentSize.controlMd
    val bottomInset = AgentFlowSpacing.s2u - (touchHeight - pillHeight) / 2
}

internal class ScrollToEndTracker(
    private val revealDistance: Float,
    private val hideDistance: Float,
    private val minimumViewport: Float,
    private val coveredHeight: Float,
) {
    var isShown by mutableStateOf(false)
        private set

    var hasNewResponse by mutableStateOf(false)
        private set

    private var awayFromEnd = false
    private var lastDistanceFromEnd = 0f
    private var enabled = false
    private var viewport = Rect.Zero
    private val decisions = mutableMapOf<Any, Rect>()

    fun scrolled(distanceFromEnd: Float) {
        lastDistanceFromEnd = distanceFromEnd
        if (distanceFromEnd >= revealDistance) awayFromEnd = true
        if (distanceFromEnd <= hideDistance) {
            awayFromEnd = false
            hasNewResponse = false
        }
        refresh()
    }

    fun markNewResponse() {
        if (lastDistanceFromEnd > hideDistance) {
            hasNewResponse = true
            refresh()
        }
    }

    fun clearNewResponse() {
        hasNewResponse = false
        refresh()
    }

    fun setEnabled(next: Boolean) {
        enabled = next
        refresh()
    }

    fun viewportMoved(bounds: Rect) {
        viewport = bounds
        refresh()
    }

    fun decisionMoved(id: Any, bounds: Rect?) {
        if (bounds == null || bounds.isEmpty) decisions.remove(id) else decisions[id] = bounds
        refresh()
    }

    private fun refresh() {
        val covered = viewport.bottom - coveredHeight
        val far = awayFromEnd || (hasNewResponse && lastDistanceFromEnd > hideDistance)
        isShown = enabled && far && viewport.height >= minimumViewport &&
            decisions.values.none { it.bottom > covered && it.top < viewport.bottom }
    }
}

internal class DistanceFromEnd {
    private data class Measured(val key: Any, val size: Int)

    private val measured = mutableMapOf<Int, Measured>()

    fun measure(layout: LazyListLayoutInfo): Float {
        val last = layout.visibleItemsInfo.lastOrNull() ?: return 0f
        layout.visibleItemsInfo.forEach { item ->
            if (measured[item.index]?.let { it.key != item.key } == true) measured.clear()
            measured[item.index] = Measured(item.key, item.size)
        }
        val averageSize = layout.visibleItemsInfo
            .asSequence()
            .map { it.size }
            .filter { it > 0 }
            .average()
            .takeUnless { it.isNaN() }
            ?.toFloat()
            ?: measured.values
                .asSequence()
                .map { it.size }
                .filter { it > 0 }
                .average()
                .takeUnless { it.isNaN() }
                ?.toFloat()
            ?: 0f
        var distance = (last.offset + last.size + layout.afterContentPadding - layout.viewportEndOffset).toFloat()
        for (index in last.index + 1 until layout.totalItemsCount) {
            val itemSize = measured[index]?.size?.toFloat() ?: averageSize
            distance += itemSize + layout.mainAxisItemSpacing
        }
        return distance
    }
}

internal val LocalScrollToEndTracker = staticCompositionLocalOf<ScrollToEndTracker?> { null }

internal fun Modifier.hidesScrollToEnd(waiting: Boolean): Modifier = composed {
    val tracker = LocalScrollToEndTracker.current
    val id = remember { Any() }
    DisposableEffect(tracker, id, waiting) {
        onDispose { tracker?.decisionMoved(id, null) }
    }
    if (tracker == null || !waiting) Modifier else Modifier.onGloballyPositioned { tracker.decisionMoved(id, it.boundsInWindow()) }
}

internal suspend fun LazyListState.moveToEnd() {
    val last = layoutInfo.totalItemsCount - 1
    if (last < 0) return
    if (currentCoroutineContext()[MotionDurationScale]?.scaleFactor == 0f) scrollToItem(last) else animateScrollToItem(last)
}

@Composable
internal fun ScrollToEndPill(
    visible: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    hasNewResponse: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val motionPaused = LocalNaraMotionPaused.current || !ValueAnimator.areAnimatorsEnabled()
    val fadeSpec = if (motionPaused) snap<Float>() else tween(AgentFlowDuration.dur2Ms)
    val surface = if (tokens.isDark) tokens.s2 else tokens.s1
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(fadeSpec),
        exit = fadeOut(fadeSpec),
        modifier = modifier.padding(bottom = ScrollToEndMetrics.bottomInset),
    ) {
        Box(
            modifier = Modifier
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .widthIn(min = NaraTouchMetrics.touchTarget)
                .shadow(elevation = AgentFlowSpacing.s1u, shape = shape, clip = false)
                .clip(shape)
                .background(surface, shape)
                .border(AgentFlowBorder.hairline, tokens.line2, shape)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .padding(horizontal = if (hasNewResponse) AgentFlowSpacing.s3u else 0.dp)
                .semantics {
                    contentDescription = if (hasNewResponse) "새 응답 · 맨 아래로" else "맨 아래로"
                }
                .testTag("scroll-to-end"),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                if (hasNewResponse) {
                    Text(
                        text = "새 응답",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
