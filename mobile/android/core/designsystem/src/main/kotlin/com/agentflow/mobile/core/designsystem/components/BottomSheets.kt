package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.LocalOverscrollFactory
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SheetState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

private object SheetScrollBarrierConnection : NestedScrollConnection {
    override fun onPostScroll(
        consumed: Offset,
        available: Offset,
        source: NestedScrollSource,
    ): Offset = if (available.y < 0f) Offset(x = 0f, y = available.y) else Offset.Zero

    override suspend fun onPostFling(
        consumed: Velocity,
        available: Velocity,
    ): Velocity = if (available.y < 0f) Velocity(x = 0f, y = available.y) else Velocity.Zero
}

fun Modifier.sheetScrollBarrier(): Modifier = nestedScroll(SheetScrollBarrierConnection)

internal fun bottomSheetDragHandleColor(tokens: AgentFlowColors): Color = tokens.fg4

val LocalSheetNotice = compositionLocalOf<(@Composable (close: () -> Unit) -> Unit)?> { null }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AgentFlowModalBottomSheet(
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    sheetState: SheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
    sheetGesturesEnabled: Boolean = true,
    dragHandle: (@Composable () -> Unit)? = {
        BottomSheetDefaults.DragHandle(
            width = 38.dp,
            height = 4.dp,
            shape = RoundedCornerShape(AgentFlowRadius.sm),
            color = bottomSheetDragHandleColor(AgentFlowTokens.colors),
        )
    },
    content: @Composable ColumnScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    ModalBottomSheet(
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        sheetState = sheetState,
        sheetGesturesEnabled = sheetGesturesEnabled,
        dragHandle = dragHandle,
        containerColor = tokens.sheetBg,
        shape = RoundedCornerShape(
            topStart = AgentFlowRadius.sheetTop,
            topEnd = AgentFlowRadius.sheetTop,
        ),
    ) {
        val notice = LocalSheetNotice.current
        notice?.invoke(onDismissRequest)
        val nestedNotice: (@Composable (() -> Unit) -> Unit)? = notice?.let { outer ->
            { close ->
                outer {
                    close()
                    onDismissRequest()
                }
            }
        }
        CompositionLocalProvider(LocalOverscrollFactory provides null, LocalSheetNotice provides nestedNotice) {
            content()
        }
    }
}
