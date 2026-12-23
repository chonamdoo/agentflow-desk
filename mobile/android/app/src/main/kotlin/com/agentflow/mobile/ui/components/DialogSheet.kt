package com.agentflow.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun DialogSheet(
    onDismissRequest: () -> Unit,
    title: @Composable () -> Unit,
    text: @Composable () -> Unit,
    confirmButton: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    dismissButton: @Composable () -> Unit = {},
    locked: Boolean = false,
    unsaved: Boolean = false,
    asAlert: Boolean = false,
) {
    if (asAlert) {
        AlertDialog(
            onDismissRequest = onDismissRequest,
            modifier = modifier.imePadding(),
            title = title,
            text = text,
            confirmButton = confirmButton,
            dismissButton = dismissButton,
        )
        return
    }
    val tokens = AgentFlowTokens.colors
    val held by rememberUpdatedState(locked)
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { it != SheetValue.Hidden || !held },
    )
    AgentFlowModalBottomSheet(
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        sheetState = sheetState,
        sheetGesturesEnabled = !unsaved && !locked,
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .imePadding()
                .navigationBarsPadding()
                .padding(start = AgentFlowSpacing.s5u, end = AgentFlowSpacing.s5u, bottom = AgentFlowSpacing.s3u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        ) {
            CompositionLocalProvider(
                LocalContentColor provides tokens.fg,
                LocalTextStyle provides MaterialTheme.typography.titleMedium,
            ) {
                Box(Modifier.semantics { heading() }) { title() }
            }
            CompositionLocalProvider(
                LocalContentColor provides tokens.fg2,
                LocalTextStyle provides MaterialTheme.typography.bodyMedium,
            ) {
                Box(Modifier.weight(1f, fill = false)) { text() }
            }
            FlowRow(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
            ) {
                dismissButton()
                confirmButton()
            }
        }
    }
}
