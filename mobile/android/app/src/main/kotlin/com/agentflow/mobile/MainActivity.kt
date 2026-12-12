package com.agentflow.mobile

import android.content.Intent
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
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

@AndroidEntryPoint
class MainActivity : FragmentActivity() {

    @Inject lateinit var biometricSigner: ActivityBiometricSigner
    @Inject lateinit var devicePrefs: DevicePrefs

    private var pendingPairingUri by mutableStateOf<String?>(null)
    private var pendingQaAnchor by mutableStateOf<QaResumeAnchor?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        biometricSigner.activity = this
        captureIncomingIntent(intent)

        setContent {
            val prefs by devicePrefs.state.collectAsStateWithLifecycle()
            val darkTheme = when (prefs.displayMode) {
                DisplayMode.SYSTEM -> isSystemInDarkTheme()
                DisplayMode.LIGHT -> false
                DisplayMode.DARK -> true
            }
            LaunchedEffect(darkTheme) {
                val style = if (darkTheme) {
                    SystemBarStyle.dark(Color.TRANSPARENT)
                } else {
                    SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                }
                enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    window.isNavigationBarContrastEnforced = false
                }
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
