package com.agentflow.mobile

import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import android.view.View
import android.view.Window
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DisplayMode
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.QaDeepLinkParser
import com.agentflow.mobile.core.model.QaPushPayloadParser
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.ui.AgentFlowAppShell
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.biometric.ActivityBiometricSigner
import dagger.hilt.android.AndroidEntryPoint
import javax.inject.Inject

internal fun resolveDarkTheme(displayMode: DisplayMode, systemDark: Boolean): Boolean = when (displayMode) {
    DisplayMode.SYSTEM -> systemDark
    DisplayMode.LIGHT -> false
    DisplayMode.DARK -> true
}

internal fun isSystemNightMode(configuration: Configuration): Boolean =
    (configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

internal fun syncSystemBarAppearance(window: Window, view: View, darkTheme: Boolean) {
    val controller = WindowCompat.getInsetsController(window, view)
    val lightBars = !darkTheme
    controller.isAppearanceLightStatusBars = lightBars
    controller.isAppearanceLightNavigationBars = lightBars
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        window.isNavigationBarContrastEnforced = false
    }
}

@AndroidEntryPoint
class MainActivity : FragmentActivity() {

    @Inject lateinit var biometricSigner: ActivityBiometricSigner
    @Inject lateinit var devicePrefs: DevicePrefs

    private var pendingPairingUri by mutableStateOf<String?>(null)
    private var pendingQaAnchor by mutableStateOf<QaResumeAnchor?>(null)
    private var lastDarkTheme: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val initialDarkTheme = resolveDarkTheme(
            displayMode = devicePrefs.state.value.displayMode,
            systemDark = isSystemNightMode(resources.configuration),
        )
        applyEdgeToEdgeAppearance(initialDarkTheme, window.decorView)
        biometricSigner.activity = this
        captureIncomingIntent(intent)

        setContent {
            val prefs by devicePrefs.state.collectAsStateWithLifecycle()
            val darkTheme = resolveDarkTheme(prefs.displayMode, isSystemInDarkTheme())
            val view = LocalView.current
            DisposableEffect(darkTheme, view) {
                applyEdgeToEdgeAppearance(darkTheme, view)
                onDispose {}
            }
            SideEffect {
                lastDarkTheme = darkTheme
                syncSystemBarAppearance(window, view, darkTheme)
            }
            AgentFlowTheme(darkTheme = darkTheme) {
                AgentFlowAppShell(
                    incomingPairingUri = pendingPairingUri,
                    onPairingUriConsumed = { pendingPairingUri = null },
                    incomingQaAnchor = pendingQaAnchor,
                    onQaAnchorConsumed = { pendingQaAnchor = null },
                    onRequestBiometric = { title, subtitle, onResult ->
                        BiometricAuthGate.authenticate(
                            activity = this@MainActivity,
                            title = title,
                            subtitle = subtitle,
                            onResult = onResult,
                        )
                    },
                )
            }
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            syncSystemBarAppearance(window, window.decorView, lastDarkTheme)
        }
    }

    private fun applyEdgeToEdgeAppearance(darkTheme: Boolean, view: View) {
        lastDarkTheme = darkTheme
        val style = if (darkTheme) {
            SystemBarStyle.dark(Color.TRANSPARENT)
        } else {
            SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
        }
        enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
        syncSystemBarAppearance(window, view, darkTheme)
    }

    override fun onDestroy() {
        if (biometricSigner.activity === this) biometricSigner.activity = null
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        captureIncomingIntent(intent)
    }

    private fun captureIncomingIntent(intent: Intent?) {
        val data = intent?.data
        if (data != null) {
            val scheme = data.scheme?.lowercase()
            val host = data.host?.lowercase()
            val isAgentFlowPair = scheme == "agentflow" && host == "pair"
            val isAfdeskPair = scheme == "afdesk-pair" && (host == "v1" || host.isNullOrEmpty())
            if (isAgentFlowPair || isAfdeskPair) {
                pendingPairingUri = data.toString()
                return
            }
            QaDeepLinkParser.parse(data.toString())?.let { anchor ->
                pendingQaAnchor = anchor
                return
            }
        }
        val extras = intent?.extras ?: return
        val extraMap = buildMap {
            for (key in extras.keySet()) {
                extras.getString(key)?.let { put(key, it) }
            }
        }
        QaPushPayloadParser.parseFromMap(extraMap)?.let { payload ->
            pendingQaAnchor = payload.toResumeAnchor()
        }
    }
}
