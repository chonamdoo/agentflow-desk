package com.agentflow.mobile.ui.components

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.currentCompositionLocalContext
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.hideFromAccessibility
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

private class MenuEntry(
    val dismiss: () -> Unit,
    val sheet: @Composable () -> Unit,
)

private class MenuHost {
    var entry by mutableStateOf<MenuEntry?>(null)
}

private val LocalMenuHost = staticCompositionLocalOf<MenuHost> { error("ActivityDrawerHost required") }

@Composable
internal fun ActivityDrawerHost(
    blocked: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val host = remember { MenuHost() }
    val entry = host.entry.takeUnless { blocked }
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val background = remember { FocusRequester() }
    LaunchedEffect(host.entry, blocked) {
        if (blocked) host.entry?.dismiss()
    }
    Box(modifier.fillMaxSize()) {
        val guard = if (entry != null) {
            Modifier.onPreviewKeyEvent { true }.clearAndSetSemantics { hideFromAccessibility() }
        } else Modifier
        Box(
            Modifier.fillMaxSize().focusRequester(background)
                .focusProperties { onEnter = { if (entry != null) cancelFocusChange() } }
                .focusGroup().then(guard),
        ) {
            CompositionLocalProvider(LocalMenuHost provides host, content = content)
        }
        if (entry != null) key(entry) {
            val drawer = rememberDrawerState(DrawerValue.Open)
            val colors = AgentFlowTokens.colors
            DisposableEffect(entry) {
                val restore = background.saveFocusedChild()
                focus.clearFocus(force = true)
                keyboard?.hide()
                onDispose {
                    if (restore && host.entry == null) background.restoreFocusedChild()
                }
            }
            BackHandler { entry.dismiss() }
            LaunchedEffect(drawer.currentValue) {
                if (drawer.isClosed) entry.dismiss()
            }
            ModalNavigationDrawer(
                drawerState = drawer,
                drawerContent = entry.sheet,
                scrimColor = colors.menuScrim,
                modifier = Modifier.fillMaxSize().onPreviewKeyEvent {
                    if (it.key != Key.Escape) return@onPreviewKeyEvent false
                    if (it.type == KeyEventType.KeyUp) entry.dismiss()
                    true
                },
            ) {}
        }
    }
}

@Composable
internal fun ActivityDrawer(onDismiss: () -> Unit, sheet: @Composable () -> Unit) {
    val host = LocalMenuHost.current
    val dismiss by rememberUpdatedState(onDismiss)
    val currentSheet by rememberUpdatedState(sheet)
    val locals by rememberUpdatedState(currentCompositionLocalContext)
    DisposableEffect(host) {
        val entry = MenuEntry({ dismiss() }) {
            CompositionLocalProvider(locals) { currentSheet() }
        }
        val previous = host.entry
        host.entry = entry
        previous?.dismiss()
        onDispose { if (host.entry === entry) host.entry = null }
    }
}
