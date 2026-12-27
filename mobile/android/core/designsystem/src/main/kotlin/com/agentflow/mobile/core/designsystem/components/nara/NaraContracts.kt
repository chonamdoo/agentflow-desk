package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.border
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class NaraLoadState {
    READY,
    EMPTY,
    LOADING,
    RUNNING,
    WAITING,
    FAILED,
    OFFLINE,
    DONE,
}

object NaraTouchMetrics {
    val touchTarget: Dp = AgentFlowComponentSize.controlMd
    val minTouchTarget: Dp = AgentFlowComponentSize.composerButton
    val rowWithSubtitleMinHeight: Dp = AgentFlowLegacySpacing.dp56
    val brandIconSize: Dp = AgentFlowComponentSize.avatarSm
}

object NaraPhoneLock {
    const val MAX_PHONE_DEPTH: Int = 3
    const val DESKTOP_ONLY_NOTICE: String = "나머지는 컴퓨터에서 바꿀 수 있어요."

    fun clampDepth(depth: Int): Int = depth.coerceIn(1, MAX_PHONE_DEPTH)

    fun allowsNestedNavigation(currentDepth: Int): Boolean = currentDepth < MAX_PHONE_DEPTH
}

object NaraReconnectionCopy {
    const val COMPOSER_CLEARED: String =
        "연결이 만료됐어요. 쓰던 글은 지워졌어요. 다시 연결한 뒤 써 주세요."
    const val DEFAULT_EXPIRED: String =
        "연결이 만료됐어요. 다시 연결해 주세요."
    const val OFFLINE: String =
        "연결이 끊겼어요. 읽던 내용은 그대로 남아 있어요."
    const val ACTION_RECONNECT: String = "다시 연결"
    const val ACTION_RETRY: String = "다시 시도"
}

@Immutable
data class NaraAlertSpec(
    val title: String,
    val body: String,
    val confirmLabel: String,
    val cancelLabel: String? = null,
    val onConfirm: () -> Unit,
    val onDismiss: () -> Unit = {},
)

val LocalNaraMotionPaused = staticCompositionLocalOf { false }

typealias NaraBackHandlerRegistration = @Composable (enabled: Boolean, onBack: () -> Unit) -> Unit

val LocalNaraBackHandler = staticCompositionLocalOf<NaraBackHandlerRegistration?> { null }

@Stable
class NaraSheetController {
    var activeSheetId by mutableStateOf<String?>(null)
        private set
    private var activeSheetDismiss: (() -> Unit)? = null

    var activeAlert by mutableStateOf<NaraAlertSpec?>(null)
        private set

    var activeOverlayId by mutableStateOf<String?>(null)
        private set
    private var activeOverlayDismiss: (() -> Unit)? = null

    val hasActiveSheet: Boolean
        get() = activeSheetId != null

    val hasActiveOverlay: Boolean
        get() = activeOverlayId != null

    fun openSheet(id: String, onDismiss: () -> Unit = {}): Boolean {
        if (activeSheetId != null && activeSheetId != id) {
            onDismiss()
            return false
        }
        activeSheetId = id
        activeSheetDismiss = onDismiss
        return true
    }

    fun closeSheet(id: String? = null) {
        if (id == null || activeSheetId == id) {
            val dismiss = activeSheetDismiss
            activeSheetId = null
            activeSheetDismiss = null
            dismiss?.invoke()
        }
    }

    fun clearSheetSlot(id: String) {
        if (activeSheetId == id) {
            activeSheetId = null
            activeSheetDismiss = null
        }
    }

    fun openAlert(spec: NaraAlertSpec): Boolean {
        if (activeAlert != null) return false
        activeAlert = spec
        return true
    }

    fun dismissAlert() {
        val current = activeAlert
        activeAlert = null
        current?.onDismiss()
    }

    fun confirmAlert() {
        val current = activeAlert ?: return
        activeAlert = null
        current.onConfirm()
    }

    fun openOverlay(id: String, onDismiss: () -> Unit = {}) {
        val prevSheetDismiss = activeSheetDismiss
        activeSheetId = null
        activeSheetDismiss = null
        prevSheetDismiss?.invoke()
        activeOverlayId = id
        activeOverlayDismiss = onDismiss
    }

    fun closeOverlay(id: String? = null) {
        if (id == null || activeOverlayId == id) {
            val dismiss = activeOverlayDismiss
            activeOverlayId = null
            activeOverlayDismiss = null
            dismiss?.invoke()
        }
    }

    fun clearOverlaySlot(id: String) {
        if (activeOverlayId == id) {
            activeOverlayId = null
            activeOverlayDismiss = null
        }
    }

    fun handleBack(): Boolean = when {
        activeAlert != null -> {
            dismissAlert()
            true
        }
        activeSheetId != null -> {
            closeSheet()
            true
        }
        activeOverlayId != null -> {
            closeOverlay()
            true
        }
        else -> false
    }
}

fun Modifier.naraFocusBorder(
    focused: Boolean,
    shape: Shape,
): Modifier = composed {
    val tokens = AgentFlowTokens.colors
    val keyboard = LocalInputModeManager.current.inputMode == InputMode.Keyboard
    if (focused && keyboard) border(AgentFlowBorder.focus, tokens.ring, shape) else this
}
