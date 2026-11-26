package com.agentflow.mobile

import android.content.Intent
import android.graphics.Color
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
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.ui.AgentFlowAppShell
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.biometric.ActivityBiometricSigner
import dagger.hilt.android.AndroidEntryPoint
import javax.inject.Inject

@AndroidEntryPoint
class MainActivity : FragmentActivity() {

    @Inject lateinit var biometricSigner: ActivityBiometricSigner

    private var pendingPairingUri by mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        biometricSigner.activity = this
        capturePairingIntent(intent)

        setContent {
            val darkTheme = isSystemInDarkTheme()
            LaunchedEffect(darkTheme) {
                val style = if (darkTheme) {
                    SystemBarStyle.dark(Color.TRANSPARENT)
                } else {
                    SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                }
                enableEdgeToEdge(statusBarStyle = style, navigationBarStyle = style)
            }
            AgentFlowTheme(darkTheme = darkTheme) {
                AgentFlowAppShell(
                    incomingPairingUri = pendingPairingUri,
                    onPairingUriConsumed = { pendingPairingUri = null },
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
        capturePairingIntent(intent)
    }

    private fun capturePairingIntent(intent: Intent?) {
        val data = intent?.data ?: return
        val scheme = data.scheme?.lowercase()
        val host = data.host?.lowercase()
        val isAgentFlowPair = scheme == "agentflow" && host == "pair"
        val isAfdeskPair = scheme == "afdesk-pair" && (host == "v1" || host.isNullOrEmpty())
        if (isAgentFlowPair || isAfdeskPair) {
            pendingPairingUri = data.toString()
        }
    }
}
