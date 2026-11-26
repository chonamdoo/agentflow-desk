package com.agentflow.mobile.core.network.vpn

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import com.agentflow.mobile.core.model.VpnTransportState
import dagger.hilt.android.qualifiers.ApplicationContext
import java.util.concurrent.ConcurrentHashMap
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

interface VpnTransportMonitor {
    val state: StateFlow<VpnTransportState>
    fun refresh()
}

@Singleton
class AndroidVpnTransportMonitor @Inject constructor(
    @ApplicationContext context: Context,
) : VpnTransportMonitor {
    private val connectivityManager =
        context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager

    private val activeVpnNetworks = ConcurrentHashMap.newKeySet<Network>()
    private val mutableState = MutableStateFlow(readCurrentState())
    override val state: StateFlow<VpnTransportState> = mutableState.asStateFlow()

    private val defaultCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            mutableState.value = readCurrentState()
        }

        override fun onCapabilitiesChanged(network: Network, networkCapabilities: NetworkCapabilities) {
            mutableState.value = readCurrentState()
        }

        override fun onLost(network: Network) {
            mutableState.value = readCurrentState()
        }
    }

    private val vpnCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            activeVpnNetworks.add(network)
            mutableState.value = readCurrentState()
        }

        override fun onLost(network: Network) {
            activeVpnNetworks.remove(network)
            mutableState.value = readCurrentState()
        }
    }

    init {
        runCatching {
            connectivityManager?.registerDefaultNetworkCallback(defaultCallback)
            val vpnRequest = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_VPN)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build()
            connectivityManager?.registerNetworkCallback(vpnRequest, vpnCallback)
        }
    }

    override fun refresh() {
        mutableState.value = readCurrentState()
    }

    private fun readCurrentState(): VpnTransportState {
        val manager = connectivityManager ?: return VpnTransportState(
            vpnInterfaceActive = false,
            hasValidatedInternet = false,
            activeTransportLabel = "네트워크 서비스 없음",
        )
        val activeCaps = manager.getNetworkCapabilities(manager.activeNetwork)
        val vpnActive = activeVpnNetworks.isNotEmpty() ||
            activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
        val validated = activeCaps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true
        val label = when {
            vpnActive -> "Tailscale / VPN 터널 활성"
            activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true -> "Wi-Fi (LAN 폴백 가능)"
            activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true -> "모바일 데이터 (VPN 필요)"
            else -> "오프라인"
        }
        return VpnTransportState(
            vpnInterfaceActive = vpnActive,
            hasValidatedInternet = validated,
            activeTransportLabel = label,
        )
    }
}
