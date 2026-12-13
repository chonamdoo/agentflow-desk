package com.agentflow.mobile

import android.content.Intent
import android.os.Bundle
import com.agentflow.mobile.core.model.QaDeepLinkParser
import com.agentflow.mobile.core.model.QaPushPayloadParser
import com.agentflow.mobile.core.model.QaResumeAnchor

internal sealed interface IncomingDeepLink {
    data class Pairing(val uri: String) : IncomingDeepLink
    data class Qa(val anchor: QaResumeAnchor) : IncomingDeepLink
}

internal data class IncomingDeepLinkState(
    val pendingPairingUri: String? = null,
    val pendingQaAnchor: QaResumeAnchor? = null,
    val launchIntentConsumed: Boolean = false,
)

internal object IncomingDeepLinkParser {
    fun parse(intent: Intent?): IncomingDeepLink? {
        if (intent == null) return null
        if ((intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return null
        val data = intent.data
        if (data != null) {
            val scheme = data.scheme?.lowercase()
            val host = data.host?.lowercase()
            val isAgentFlowPair = scheme == "agentflow" && host == "pair"
            val isAfdeskPair = scheme == "afdesk-pair" && (host == "v1" || host.isNullOrEmpty())
            if (isAgentFlowPair || isAfdeskPair) {
                return IncomingDeepLink.Pairing(data.toString())
            }
            QaDeepLinkParser.parse(data.toString())?.let { anchor ->
                return IncomingDeepLink.Qa(anchor)
            }
        }
        val extras = intent.extras ?: return null
        val extraMap = buildMap {
            for (key in extras.keySet()) {
                extras.getString(key)?.let { put(key, it) }
            }
        }
        return QaPushPayloadParser.parseFromMap(extraMap)?.let { payload ->
            IncomingDeepLink.Qa(payload.toResumeAnchor())
        }
    }

    fun stripConsumedDeepLink(intent: Intent?): Intent? {
        val source = intent ?: return null
        val cleaned = Intent(source)
        val data = cleaned.data
        if (data != null) {
            val scheme = data.scheme?.lowercase()
            val host = data.host?.lowercase()
            val isPair = (scheme == "agentflow" && host == "pair") ||
                (scheme == "afdesk-pair" && (host == "v1" || host.isNullOrEmpty()))
            val isQa = QaDeepLinkParser.parse(data.toString()) != null
            if (isPair || isQa) {
                cleaned.data = null
            }
        }
        cleaned.extras?.let { extras ->
            val extraMap = buildMap {
                for (key in extras.keySet()) {
                    extras.getString(key)?.let { put(key, it) }
                }
            }
            if (QaPushPayloadParser.parseFromMap(extraMap) != null) {
                for (key in extraMap.keys) {
                    cleaned.removeExtra(key)
                }
            }
        }
        return cleaned
    }
}

internal class IncomingDeepLinkGate(
    initialState: IncomingDeepLinkState = IncomingDeepLinkState(),
) {
    var state: IncomingDeepLinkState = initialState
        private set

    fun restoreState(savedInstanceState: Bundle?) {
        if (savedInstanceState == null) return
        val restoredLaunchConsumed = savedInstanceState.getBoolean(KEY_LAUNCH_INTENT_CONSUMED, true)
        val restoredPairing = savedInstanceState.getString(KEY_PENDING_PAIRING_URI)
        val restoredQa = savedInstanceState.getString(KEY_PENDING_QA_URI)?.let(QaDeepLinkParser::parse)
        state = IncomingDeepLinkState(
            pendingPairingUri = restoredPairing,
            pendingQaAnchor = restoredQa,
            launchIntentConsumed = restoredLaunchConsumed,
        )
    }

    fun saveState(outState: Bundle) {
        outState.putBoolean(KEY_LAUNCH_INTENT_CONSUMED, state.launchIntentConsumed)
        if (state.pendingPairingUri != null) {
            outState.putString(KEY_PENDING_PAIRING_URI, state.pendingPairingUri)
        } else {
            outState.remove(KEY_PENDING_PAIRING_URI)
        }
        val qaAnchor = state.pendingQaAnchor
        if (qaAnchor != null) {
            outState.putString(KEY_PENDING_QA_URI, QaDeepLinkParser.toUriString(qaAnchor))
        } else {
            outState.remove(KEY_PENDING_QA_URI)
        }
    }

    fun onLaunchIntent(intent: Intent?, restoredFromSavedState: Boolean): IncomingDeepLink? {
        if (restoredFromSavedState || state.launchIntentConsumed) {
            state = state.copy(launchIntentConsumed = true)
            return null
        }
        state = state.copy(launchIntentConsumed = true)
        return accept(intent)
    }

    fun onNewIntent(intent: Intent?): IncomingDeepLink? {
        state = state.copy(launchIntentConsumed = true)
        return accept(intent)
    }

    fun markPairingConsumed() {
        state = state.copy(pendingPairingUri = null, launchIntentConsumed = true)
    }

    fun markQaConsumed() {
        state = state.copy(pendingQaAnchor = null, launchIntentConsumed = true)
    }

    private fun accept(intent: Intent?): IncomingDeepLink? {
        val parsed = IncomingDeepLinkParser.parse(intent) ?: return null
        state = when (parsed) {
            is IncomingDeepLink.Pairing -> state.copy(pendingPairingUri = parsed.uri)
            is IncomingDeepLink.Qa -> state.copy(pendingQaAnchor = parsed.anchor)
        }
        return parsed
    }

    companion object {
        private const val KEY_LAUNCH_INTENT_CONSUMED = "agentflow.deeplink.launch_intent_consumed"
        private const val KEY_PENDING_PAIRING_URI = "agentflow.deeplink.pending_pairing_uri"
        private const val KEY_PENDING_QA_URI = "agentflow.deeplink.pending_qa_uri"
    }
}
