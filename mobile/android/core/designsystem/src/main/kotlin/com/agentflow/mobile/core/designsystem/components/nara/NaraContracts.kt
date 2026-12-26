package com.agentflow.mobile.core.designsystem.components.nara

import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

enum class NaraPartId(val wire: String) {
    SHELL("shell"),
    HEAD("head"),
    DOCK("dock"),
    SHEET("sheet"),
    MSG("msg"),
    INPUT("input"),
    ASK("ask"),
    RUN("run"),
    FLOW("flow"),
    OUT("out"),
    NOTE("note"),
    ROW("row"),
    VIEW("view"),
    SIFT("sift"),
    SENT("sent"),
    HIST("hist"),
    NUM("num"),
    CAL("cal"),
    PICK("pick"),
    FORM("form"),
    STOP("stop"),
}

enum class NaraLoadState {
    READY,
    EMPTY,
    LOADING,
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
    val destructive: Boolean = false,
    val onConfirm: () -> Unit,
    val onDismiss: () -> Unit = {},
)

@Stable
class NaraSheetController {
    var activeSheetId by mutableStateOf<String?>(null)
        private set
    var activeAlert by mutableStateOf<NaraAlertSpec?>(null)
        private set
    var activeOverlayId by mutableStateOf<String?>(null)
        private set

    val hasActiveSheet: Boolean
        get() = activeSheetId != null

    val hasActiveOverlay: Boolean
        get() = activeOverlayId != null

    fun openSheet(id: String): Boolean {
        if (activeSheetId != null && activeSheetId != id) return false
        activeSheetId = id
        return true
    }

    fun closeSheet(id: String? = null) {
        if (id == null || activeSheetId == id) {
            activeSheetId = null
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

    fun openOverlay(id: String) {
        activeSheetId = null
        activeOverlayId = id
    }

    fun closeOverlay(id: String? = null) {
        if (id == null || activeOverlayId == id) {
            activeOverlayId = null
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

fun Modifier.naraFocusRing(
    shape: Shape,
    interactionSource: MutableInteractionSource? = null,
): Modifier = composed {
    val tokens = AgentFlowTokens.colors
    var focused by remember { mutableStateOf(false) }
    val keyboard = LocalInputModeManager.current.inputMode == InputMode.Keyboard
    val source = interactionSource ?: remember { MutableInteractionSource() }
    this
        .onFocusChanged { focused = it.isFocused }
        .focusable(interactionSource = source)
        .let { base ->
            if (focused && keyboard) base.border(AgentFlowBorder.focus, tokens.ring, shape) else base
        }
}
