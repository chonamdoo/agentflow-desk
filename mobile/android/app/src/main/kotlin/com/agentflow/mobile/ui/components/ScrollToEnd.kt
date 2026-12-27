package com.agentflow.mobile.ui.components

import androidx.compose.animation.AnimatedVisibility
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
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDownward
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
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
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

    private var awayFromEnd = false
    private var enabled = false
    private var viewport = Rect.Zero
    private val decisions = mutableMapOf<Any, Rect>()

    fun scrolled(distanceFromEnd: Float) {
        if (distanceFromEnd >= revealDistance) awayFromEnd = true
        if (distanceFromEnd <= hideDistance) awayFromEnd = false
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
        isShown = enabled && awayFromEnd && viewport.height >= minimumViewport &&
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
internal fun ScrollToEndPill(visible: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    val surface = if (tokens.isDark) tokens.s2 else tokens.s1
    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(tween(AgentFlowDuration.dur2Ms)),
        exit = fadeOut(tween(AgentFlowDuration.dur2Ms)),
        modifier = modifier.padding(bottom = ScrollToEndMetrics.bottomInset),
    ) {
        Box(
            modifier = Modifier
                .heightIn(min = ScrollToEndMetrics.touchHeight)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    role = Role.Button,
                    onClick = onClick,
                )
                .testTag("scroll-to-end"),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                modifier = Modifier
                    .heightIn(min = ScrollToEndMetrics.pillHeight)
                    .shadow(AgentFlowSpacing.s1_5u, shape)
                    .background(surface, shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape)
                    .padding(horizontal = AgentFlowSpacing.s3u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    Icons.Rounded.ArrowDownward,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
                Text("맨 아래로", style = MaterialTheme.typography.labelMedium, color = tokens.fg, maxLines = 1)
            }
        }
    }
}
