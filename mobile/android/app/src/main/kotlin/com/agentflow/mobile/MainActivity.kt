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
import androidx.activity.viewModels
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.hideFromAccessibility
import androidx.core.view.WindowCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.agentflow.mobile.biometric.ActivityBiometricCoordinator
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.DisplayMode
import com.agentflow.mobile.ui.AgentFlowAppShell
import com.agentflow.mobile.ui.BiometricAuthGate
import com.agentflow.mobile.ui.components.ActivityDrawerHost
import com.agentflow.mobile.ui.components.NotificationDeepLinkGateOverlay
import com.agentflow.mobile.viewmodel.NotificationDeepLinkViewModel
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

    @Inject lateinit var biometricCoordinator: ActivityBiometricCoordinator
    @Inject lateinit var devicePrefs: DevicePrefs
    @Inject lateinit var ongoingStatusNotifier: com.agentflow.mobile.notification.OngoingStatusNotifier
    @Inject lateinit var pendingPairingDraftStore: PendingPairingDraftStore

    private val notificationDeepLinkViewModel: NotificationDeepLinkViewModel by viewModels()
    private val deepLinkGate = IncomingDeepLinkGate()

    private var pendingPairingUri by mutableStateOf<String?>(null)
    private var lastDarkTheme: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val initialDarkTheme = resolveDarkTheme(
            displayMode = devicePrefs.state.value.displayMode,
            systemDark = isSystemNightMode(resources.configuration),
        )
        applyEdgeToEdgeAppearance(initialDarkTheme, window.decorView)
        biometricCoordinator.attachHost(
            hostToken = this,
            channelFactory = BiometricAuthGate.createChannelFactory(this),
            onDeepLinkResult = { succeeded, available, deliveryId, authGeneration ->
                notificationDeepLinkViewModel.onBiometricResult(
                    succeeded = succeeded,
                    biometricAvailable = available,
                    expectedDeliveryId = deliveryId,
                    expectedAuthGeneration = authGeneration,
                )
            },
        )

        deepLinkGate.restoreState(savedInstanceState)
        val launchLink = deepLinkGate.onLaunchIntent(intent, restoredFromSavedState = savedInstanceState != null)
        if (launchLink is IncomingDeepLink.Pairing) {
            pendingPairingDraftStore.save(launchLink.uri)
        }
        pendingPairingUri = deepLinkGate.state.pendingPairingUri
        if (pendingPairingUri == null && savedInstanceState == null) {
            pendingPairingUri = pendingPairingDraftStore.readValid()
        }
        if (savedInstanceState != null) {
            restoreNotificationDeepLinkState(savedInstanceState)
        } else if (launchLink !is IncomingDeepLink.Pairing) {
            captureNotificationDeepLink(intent)
        }
        if (deepLinkGate.state.pendingQaAnchor != null) {
            deepLinkGate.markQaConsumed()
        }

        setContent {
            val prefs by devicePrefs.state.collectAsStateWithLifecycle()
            val machineState by notificationDeepLinkViewModel.machineState.collectAsStateWithLifecycle()
            val gate = machineState.gate
            val darkTheme = resolveDarkTheme(prefs.displayMode, isSystemInDarkTheme())
            val view = LocalView.current
            DisposableEffect(darkTheme, view) {
                applyEdgeToEdgeAppearance(darkTheme, view)
                onDispose {}
            }

            LaunchedEffect(gate) {
                if (gate is NotificationDeepLinkGateState.LockedPendingAuth) {
                    triggerDeepLinkBiometric(
                        deliveryId = gate.request.deliveryId,
                        authGeneration = gate.authGeneration,
                        title = gate.promptTitle,
                        subtitle = gate.promptSubtitle,
                    )
                } else {
                    biometricCoordinator.clearDeepLinkAuth()
                }
            }

            val readyRoute = gate as? NotificationDeepLinkGateState.ReadyToRoute
            val isGateBlocking = gate is NotificationDeepLinkGateState.AwaitingHostHydration ||
                gate is NotificationDeepLinkGateState.LockedPendingAuth ||
                gate is NotificationDeepLinkGateState.Blocked

            val shellModifier = if (isGateBlocking) {
                Modifier
                    .fillMaxSize()
                    .focusGroup()
                    .focusProperties {
                        canFocus = false
                        onEnter = { cancelFocusChange() }
                    }
                    .onPreviewKeyEvent { true }
                    .clearAndSetSemantics { hideFromAccessibility() }
            } else {
                Modifier.fillMaxSize()
            }

            AgentFlowTheme(darkTheme = darkTheme) {
                Box(modifier = Modifier.fillMaxSize()) {
                    ActivityDrawerHost(blocked = isGateBlocking, modifier = shellModifier) {
                        AgentFlowAppShell(
                            incomingPairingUri = pendingPairingUri,
                            onPairingUriConsumed = {
                                deepLinkGate.markPairingConsumed()
                                IncomingDeepLinkParser.stripConsumedDeepLink(intent)?.let(::setIntent)
                                pendingPairingUri = deepLinkGate.state.pendingPairingUri
                            },
                            incomingNotificationRoute = readyRoute,
                            hasPendingNotificationDeepLink = gate !is NotificationDeepLinkGateState.Idle,
                            onNotificationTargetConsumed = {
                                readyRoute?.let {
                                    notificationDeepLinkViewModel.onRouteConsumed(it.request.deliveryId)
                                    if (it.request.target is NotificationDeepLinkTarget.QaDetail) {
                                        deepLinkGate.markQaConsumed()
                                        IncomingDeepLinkParser.stripConsumedDeepLink(intent)?.let(::setIntent)
                                    }
                                }
                            },
                            onRequestBiometric = { title, subtitle, onResult ->
                                biometricCoordinator.requestShellAuth(
                                    title = title,
                                    subtitle = subtitle,
                                    onResult = onResult,
                                )
                            },
                            devicePrefs = devicePrefs,
                        )
                    }
                    NotificationDeepLinkGateOverlay(
                        gate = gate,
                        onAuthenticate = {
                            val locked = gate as? NotificationDeepLinkGateState.LockedPendingAuth
                            if (locked != null) {
                                triggerDeepLinkBiometric(
                                    deliveryId = locked.request.deliveryId,
                                    authGeneration = locked.authGeneration,
                                    title = locked.promptTitle,
                                    subtitle = locked.promptSubtitle,
                                )
                            }
                        },
                        onRetryAuth = notificationDeepLinkViewModel::retryAuth,
                        onDismiss = notificationDeepLinkViewModel::dismiss,
                    )
                }
            }
        }
    }

    override fun onStop() {
        if (!isChangingConfigurations) {
            biometricCoordinator.onHostBackgrounded()
            notificationDeepLinkViewModel.onBackgroundOrScreenOff()
            ongoingStatusNotifier.onAppBackgrounded()
        }
        super.onStop()
    }

    override fun onStart() {
        ongoingStatusNotifier.onAppForegrounded()
        super.onStart()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        deepLinkGate.saveState(outState)
        val consumed = ArrayList(notificationDeepLinkViewModel.consumedDeliveryIds())
        if (consumed.isNotEmpty()) {
            outState.putStringArrayList(STATE_CONSUMED_DELIVERY_IDS, consumed)
        }
        val pending = notificationDeepLinkViewModel.pendingRequestForSave()
        if (pending != null) {
            val map = NotificationDeepLinkParser.toBundleMap(pending)
            val bundle = Bundle()
            map.forEach { (k, v) -> bundle.putString(k, v) }
            outState.putBundle(STATE_PENDING_DEEP_LINK, bundle)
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
        biometricCoordinator.detachHost(
            hostToken = this,
            changingConfigurations = isChangingConfigurations,
        )
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val newLink = deepLinkGate.onNewIntent(intent)
        if (newLink is IncomingDeepLink.Pairing) {
            pendingPairingDraftStore.save(newLink.uri)
            pendingPairingUri = deepLinkGate.state.pendingPairingUri
            return
        }
        captureNotificationDeepLink(intent)
        if (deepLinkGate.state.pendingQaAnchor != null) {
            deepLinkGate.markQaConsumed()
        }
    }

    private fun triggerDeepLinkBiometric(
        deliveryId: String,
        authGeneration: Long,
        title: String,
        subtitle: String,
    ) {
        biometricCoordinator.requestDeepLinkAuth(
            deliveryId = deliveryId,
            authGeneration = authGeneration,
            title = title,
            subtitle = subtitle,
        )
    }

    private fun restoreNotificationDeepLinkState(savedInstanceState: Bundle) {
        val consumed = savedInstanceState.getStringArrayList(STATE_CONSUMED_DELIVERY_IDS)
        if (consumed != null) {
            notificationDeepLinkViewModel.restoreConsumedDeliveries(consumed)
        }
        if (notificationDeepLinkViewModel.machineState.value.gate !is NotificationDeepLinkGateState.Idle) {
            return
        }
        val pendingBundle = savedInstanceState.getBundle(STATE_PENDING_DEEP_LINK)
        if (pendingBundle != null) {
            val map = buildMap {
                for (key in pendingBundle.keySet()) {
                    pendingBundle.getString(key)?.let { put(key, it) }
                }
            }
            NotificationDeepLinkParser.fromBundleMap(map, System.currentTimeMillis())?.let { restored ->
                notificationDeepLinkViewModel.receiveRequest(restored)
            }
        }
    }

    private fun captureNotificationDeepLink(intent: Intent?) {
        if (intent == null) return
        if ((intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return
        val data = intent.data
        val nowMs = System.currentTimeMillis()
        if (data != null) {
            val scheme = data.scheme?.lowercase()
            val host = data.host?.lowercase()
            val isAgentFlowPair = scheme == "agentflow" && host == "pair"
            val isAfdeskPair = scheme == "afdesk-pair" && (host == "v1" || host.isNullOrEmpty())
            if (isAgentFlowPair || isAfdeskPair) {
                return
            }
            if (scheme == "agentflow") {
                NotificationDeepLinkParser.parseUri(data.toString(), nowMs)?.let { request ->
                    notificationDeepLinkViewModel.receiveRequest(request)
                }
                return
            }
        }
        val extras = intent.extras ?: return
        val extraMap = buildMap {
            for (key in extras.keySet()) {
                extras.getString(key)?.let { put(key, it) }
            }
        }
        NotificationDeepLinkParser.parseExtras(extraMap, nowMs)?.let { request ->
            notificationDeepLinkViewModel.receiveRequest(request)
        }
    }

    private companion object {
        const val STATE_CONSUMED_DELIVERY_IDS = "af_notif_consumed_delivery_ids"
        const val STATE_PENDING_DEEP_LINK = "af_notif_pending_deep_link"
    }
}
