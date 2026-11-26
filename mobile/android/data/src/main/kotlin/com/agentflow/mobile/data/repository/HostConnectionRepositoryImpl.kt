package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleHostValidator
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.api.UnauthenticatedAgentFlowApiService
import com.agentflow.mobile.core.network.dto.PairExchangeRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.AndroidVpnTransportMonitor
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

@Singleton
class HostConnectionRepositoryImpl internal constructor(
    private val store: HostProfileStore,
    private val activeHostRegistry: ActiveHostRegistry,
    private val unauthenticatedApiService: UnauthenticatedAgentFlowApiService,
    private val vpnMonitor: VpnTransportMonitor,
    private val apiService: AgentFlowApiService,
    private val biometricKeys: BiometricKeyProvider,
    private val scope: CoroutineScope,
    private val clockMs: () -> Long,
) : HostConnectionRepository {

    @Inject
    constructor(
        store: EncryptedHostProfileStore,
        activeHostRegistry: ActiveHostRegistry,
        unauthenticatedApiService: UnauthenticatedAgentFlowApiService,
        vpnMonitor: AndroidVpnTransportMonitor,
        apiService: AgentFlowApiService,
        biometricKeys: BiometricKeyProvider,
    ) : this(
        store = store,
        activeHostRegistry = activeHostRegistry,
        unauthenticatedApiService = unauthenticatedApiService,
        vpnMonitor = vpnMonitor,
        apiService = apiService,
        biometricKeys = biometricKeys,
        scope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
        clockMs = { System.currentTimeMillis() },
    )

    private val mutableProfiles = MutableStateFlow<List<HostProfile>>(emptyList())
    private val mutableActiveProfile = MutableStateFlow<HostProfile?>(null)

    override val profiles: StateFlow<List<HostProfile>> = mutableProfiles.asStateFlow()
    override val activeProfile: StateFlow<HostProfile?> = mutableActiveProfile.asStateFlow()
    override val vpnState: StateFlow<VpnTransportState> = vpnMonitor.state

    init {
        scope.launch {
            store.profilesFlow.collect { stored ->
                val active = stored.firstOrNull { it.isActive } ?: stored.firstOrNull()
                val token = active?.let { store.readToken(it.id) }
                activeHostRegistry.update(active?.baseUrl, token)
                mutableProfiles.value = stored
                mutableActiveProfile.value = active
            }
        }
    }

    override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
        val storedProfiles = store.readProfiles()
        val previousEpoch = storedProfiles.firstOrNull { it.id == profile.id }?.pairedAtEpochMs
            ?: mutableActiveProfile.value?.pairedAtEpochMs
            ?: 0L
        val nextEpoch = if (profile.pairedAtEpochMs > previousEpoch) {
            profile.pairedAtEpochMs
        } else {
            maxOf(clockMs(), previousEpoch + 1L)
        }
        val activated = profile.copy(isActive = true, pairedAtEpochMs = nextEpoch)
        val current = storedProfiles.filterNot { it.id == activated.id }.map { it.copy(isActive = false) }
        val updated = listOf(activated) + current
        if (bearerToken != null) {
            store.saveToken(activated.id, bearerToken)
        }
        store.saveProfiles(updated)
        val effectiveToken = bearerToken ?: store.readToken(activated.id)
        activeHostRegistry.update(activated.baseUrl, effectiveToken)
        mutableProfiles.value = updated
        mutableActiveProfile.value = activated
    }

    override suspend fun switchActiveHost(profileId: String): HostProfile? {
        val current = store.readProfiles()
        val target = current.firstOrNull { it.id == profileId } ?: return null
        val activated = target.copy(isActive = true)
        val updated = current.map { it.copy(isActive = it.id == profileId) }
        val token = store.readToken(profileId)
        store.saveProfiles(updated)
        activeHostRegistry.update(activated.baseUrl, token)
        mutableProfiles.value = updated
        mutableActiveProfile.value = activated
        return activated
    }

    override suspend fun removeProfile(profileId: String) {
        val remaining = store.readProfiles().filterNot { it.id == profileId }
        val nextActive = remaining.firstOrNull { it.isActive } ?: remaining.firstOrNull()
        val normalized = remaining.map { it.copy(isActive = it.id == nextActive?.id) }
        store.saveProfiles(normalized)
        store.saveToken(profileId, null)
        val token = nextActive?.let { store.readToken(it.id) }
        activeHostRegistry.update(nextActive?.baseUrl, token)
        mutableProfiles.value = normalized
        mutableActiveProfile.value = nextActive
    }

    override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> {
        val baseUrl = payload.primaryBaseUrl.trimEnd('/')
        if (!TailscaleHostValidator.isSecureForBearer(baseUrl)) {
            return Result.failure(IllegalArgumentException("인증 토큰(Bearer)을 사용하는 원격 호스트는 HTTPS를 사용해야 합니다"))
        }
        if (!TailscaleHostValidator.isValidAgUiTemplate(payload.agUiTemplate)) {
            return Result.failure(IllegalArgumentException("유효하지 않은 AG-UI 스트림 경로 템플릿입니다"))
        }

        var resolvedToken = payload.pairingCodeOrToken
        var resolvedScope = payload.scope
        var resolvedEnv = payload.environmentId

        if (payload.isExchangeCode) {
            val envId = resolvedEnv ?: runCatching {
                unauthenticatedApiService.getEnvironmentInfo("$baseUrl/.well-known/afdesk/environment").body()?.environmentId
            }.getOrNull().orEmpty()

            if (envId.isBlank()) {
                return Result.failure(IllegalStateException("서버 환경 ID(env)를 확인할 수 없어 페어링 교환에 실패했습니다"))
            }

            val exchangeResponse = runCatching {
                unauthenticatedApiService.exchangePairingCode(
                    fullUrl = "$baseUrl/api/auth/pair/exchange",
                    request = PairExchangeRequestDto(
                        code = payload.pairingCodeOrToken,
                        deviceLabel = deviceLabel.ifBlank { "Android" },
                        env = envId,
                        biometricPublicKey = biometricKeys.publicKeyBase64(),
                    ),
                )
            }.getOrElse { error ->
                // Only a transport failure means the phone cannot reach the host; a bad reply is a different problem.
                return Result.failure(
                    if (error is java.io.IOException) {
                        PairingFailedException(PairingFailureReason.NOT_ON_TAILNET, error.message ?: "호스트에 연결할 수 없습니다")
                    } else {
                        PairingFailedException(PairingFailureReason.OTHER, "호스트의 응답을 해석하지 못했습니다")
                    },
                )
            }

            val body = exchangeResponse.body()
            if (!exchangeResponse.isSuccessful || body == null) {
                val errorCode = exchangeResponse.errorBody()?.string()?.let { raw ->
                    Regex(""""code"\s*:\s*"([a-z_]+)"""").find(raw)?.groupValues?.get(1)
                }
                val reason = when (errorCode) {
                    "invalid_pairing_code", "pairing_code_burned", "rate_limited" -> PairingFailureReason.TICKET_EXPIRED
                    "tailscale_ingress_required" -> PairingFailureReason.NOT_ON_TAILNET
                    else -> PairingFailureReason.OTHER
                }
                return Result.failure(
                    PairingFailedException(reason, "페어링 교환 실패 (HTTP ${exchangeResponse.code()}${errorCode?.let { " · $it" }.orEmpty()})"),
                )
            }
            resolvedToken = body.sessionToken
            resolvedScope = body.scope
            resolvedEnv = body.hostId.ifBlank { envId }
        }

        val hostName = baseUrl.substringAfter("://").substringBefore("/")
        val profile = HostProfile(
            id = "pair-${hostName.replace(":", "-").replace(".", "-")}",
            displayName = hostName,
            baseUrl = baseUrl,
            tailscaleHost = payload.tailscaleHost,
            lanHost = payload.lanHost,
            transportKind = payload.transportKind,
            environmentId = resolvedEnv,
            scope = resolvedScope,
            agUiTemplate = payload.agUiTemplate,
            isActive = true,
        )
        saveAndActivateProfile(profile, resolvedToken)
        return Result.success(mutableActiveProfile.value ?: profile)
    }

    override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult {
        vpnMonitor.refresh()
        val cleanBase = baseUrl.trimEnd('/')
        val started = System.currentTimeMillis()
        return runCatching {
            val response = unauthenticatedApiService.probeHealth("$cleanBase/api/health")
            val latency = (System.currentTimeMillis() - started).coerceAtLeast(1L)
            val body = response.body()
            if (response.isSuccessful && body?.ok == true) {
                HostProbeResult(
                    reachable = true,
                    serverVersion = body.version,
                    latencyMs = latency,
                )
            } else {
                HostProbeResult(
                    reachable = false,
                    latencyMs = latency,
                    errorMessage = "응답 오류 (HTTP ${response.code()})",
                )
            }
        }.getOrElse { error ->
            HostProbeResult(
                reachable = false,
                latencyMs = (System.currentTimeMillis() - started).coerceAtLeast(1L),
                errorMessage = error.message ?: "호스트에 연결할 수 없습니다",
            )
        }
    }

    override suspend fun previewHost(baseUrl: String): HostPreview {
        val cleanBase = baseUrl.trimEnd('/')
        val env = runCatching {
            unauthenticatedApiService.getEnvironmentInfo("$cleanBase/.well-known/afdesk/environment").body()
        }.getOrNull()
        val health = runCatching { unauthenticatedApiService.probeHealth("$cleanBase/api/health").body() }.getOrNull()
        return HostPreview(
            environmentId = env?.environmentId?.takeIf { it.isNotBlank() },
            serverVersion = (env?.serverVersion?.takeIf { it.isNotBlank() } ?: health?.version?.takeIf { it.isNotBlank() }),
            afVersion = env?.afVersion?.takeIf { it.isNotBlank() },
        )
    }

    override suspend fun activeBearerToken(): String? {
        val active = mutableActiveProfile.value ?: return null
        return store.readToken(active.id)
    }

    override suspend fun signOutActiveDevice(): Result<Unit> {
        val active = mutableActiveProfile.value ?: return Result.failure(IllegalStateException("연결된 Desk 호스트가 없습니다"))
        val response = runCatching { apiService.signOut() }.getOrElse { return Result.failure(it) }
        if (!response.isSuccessful) {
            return Result.failure(IllegalStateException("연결 해제 요청 실패 (HTTP ${response.code()})"))
        }
        removeProfile(active.id)
        return Result.success(Unit)
    }
}
