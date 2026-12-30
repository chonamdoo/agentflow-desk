package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleHostValidator
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.api.OneShotJsonRequestBody
import com.agentflow.mobile.core.network.api.UnauthenticatedAgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.PairExchangeRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.AndroidVpnTransportMonitor
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostProfilesSnapshot
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.Json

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
    private val json: Json = NetworkModule.provideJson(),
    private val sessionExpiry: SessionExpiry = SessionExpiry(),
) : HostConnectionRepository {

    @Inject
    constructor(
        store: EncryptedHostProfileStore,
        activeHostRegistry: ActiveHostRegistry,
        unauthenticatedApiService: UnauthenticatedAgentFlowApiService,
        vpnMonitor: AndroidVpnTransportMonitor,
        apiService: AgentFlowApiService,
        biometricKeys: BiometricKeyProvider,
        json: Json,
        sessionExpiry: SessionExpiry,
    ) : this(
        store = store,
        activeHostRegistry = activeHostRegistry,
        unauthenticatedApiService = unauthenticatedApiService,
        vpnMonitor = vpnMonitor,
        apiService = apiService,
        biometricKeys = biometricKeys,
        scope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
        clockMs = { System.currentTimeMillis() },
        json = json,
        sessionExpiry = sessionExpiry,
    )

    private val storeWrites = Mutex()
    private val mutableProfiles = MutableStateFlow<List<HostProfile>>(emptyList())
    private val mutableActiveProfile = MutableStateFlow<HostProfile?>(null)
    private val mutableProfilesLoaded = MutableStateFlow(false)
    private val mutableProfilesSnapshot = MutableStateFlow(HostProfilesSnapshot())

    override val profiles: StateFlow<List<HostProfile>> = mutableProfiles.asStateFlow()
    override val activeProfile: StateFlow<HostProfile?> = mutableActiveProfile.asStateFlow()
    override val vpnState: StateFlow<VpnTransportState> = vpnMonitor.state
    override val profilesLoaded: StateFlow<Boolean> = mutableProfilesLoaded.asStateFlow()
    override val profilesSnapshot: StateFlow<HostProfilesSnapshot> = mutableProfilesSnapshot.asStateFlow()

    init {
        activeHostRegistry.addUnauthorizedListener { endpoint ->
            val active = mutableActiveProfile.value ?: return@addUnauthorizedListener
            val matchesHost = endpoint.hostId == null || endpoint.hostId == active.id
            val matchesEpoch = endpoint.pairedAtEpochMs == 0L || endpoint.pairedAtEpochMs == active.pairedAtEpochMs
            if (matchesHost && matchesEpoch && active.baseUrl == endpoint.baseUrl && activeHostRegistry.snapshot() === endpoint) {
                sessionExpiry.expire(active)
            }
        }
        scope.launch {
            try {
                storeWrites.withLock { store.forgetUnlistedTokens() }
            } catch (_: IOException) {
                return@launch
            }
        }
        scope.launch {
            store.profilesFlow.collect { stored ->
                val active = stored.firstOrNull { it.isActive } ?: stored.firstOrNull()
                val token = active?.let { store.readToken(it.id) }
                publishActiveHost(stored, active, token, loaded = true)
            }
        }
    }

    private fun publishActiveHost(
        profiles: List<HostProfile>,
        active: HostProfile?,
        token: String?,
        loaded: Boolean = mutableProfilesLoaded.value,
    ) {
        activeHostRegistry.update(
            baseUrl = active?.baseUrl,
            bearerToken = token,
            hostId = active?.id,
            pairedAtEpochMs = active?.pairedAtEpochMs ?: 0L,
            initiallyRevoked = active != null && sessionExpiry.isExpired(active),
        )
        mutableProfiles.value = profiles
        mutableActiveProfile.value = active
        if (loaded) {
            mutableProfilesLoaded.value = true
        }
        mutableProfilesSnapshot.value = HostProfilesSnapshot(
            profiles = profiles,
            activeProfile = active,
            isLoaded = loaded,
        )
    }

    override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = storeWrites.withLock {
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
        publishActiveHost(updated, activated, effectiveToken)
    }

    override suspend fun switchActiveHost(profileId: String): HostProfile? = storeWrites.withLock {
        val current = store.readProfiles()
        val target = current.firstOrNull { it.id == profileId } ?: return@withLock null
        val activated = target.copy(isActive = true)
        val updated = current.map { it.copy(isActive = it.id == profileId) }
        val token = store.readToken(profileId)
        store.saveProfiles(updated)
        publishActiveHost(updated, activated, token)
        activated
    }

    override suspend fun removeProfile(profileId: String) = storeWrites.withLock {
        val remaining = store.readProfiles().filterNot { it.id == profileId }
        val nextActive = remaining.firstOrNull { it.isActive } ?: remaining.firstOrNull()
        val normalized = remaining.map { it.copy(isActive = it.id == nextActive?.id) }
        store.saveToken(profileId, null)
        store.saveProfiles(normalized)
        val token = nextActive?.let { store.readToken(it.id) }
        publishActiveHost(normalized, nextActive, token)
    }

    override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> {
        val baseUrl = payload.primaryBaseUrl.trimEnd('/')
        if (!TailscaleHostValidator.isSecureForBearer(baseUrl)) {
            return Result.failure(IllegalArgumentException("인증 토큰(Bearer)을 사용하는 원격 호스트는 HTTPS를 사용해야 합니다"))
        }
        if (!TailscaleHostValidator.isValidAgUiTemplate(payload.agUiTemplate)) {
            return Result.failure(IllegalArgumentException("유효하지 않은 AG-UI 스트림 경로 템플릿입니다"))
        }
        if (payload.isExpiredAt(clockMs())) {
            return Result.failure(PairingFailedException(PairingFailureReason.TICKET_EXPIRED, "QR 유효 시간이 지났습니다"))
        }

        val session = if (payload.isExchangeCode) {
            exchangePairingCode(baseUrl, payload, deviceLabel).getOrElse { return Result.failure(it) }
        } else {
            PairedSession(payload.pairingCodeOrToken, payload.scope, payload.environmentId)
        }

        val hostName = baseUrl.substringAfter("://").substringBefore("/")
        val profile = HostProfile(
            id = "pair-${hostName.replace(":", "-").replace(".", "-")}",
            displayName = hostName,
            baseUrl = baseUrl,
            tailscaleHost = payload.tailscaleHost,
            lanHost = payload.lanHost,
            transportKind = payload.transportKind,
            environmentId = session.environmentId,
            scope = session.scope,
            agUiTemplate = payload.agUiTemplate,
            isActive = true,
        )
        saveAndActivateProfile(profile, session.bearerToken)
        return Result.success(mutableActiveProfile.value ?: profile)
    }

    private data class PairedSession(val bearerToken: String, val scope: String, val environmentId: String?)

    private suspend fun exchangePairingCode(
        baseUrl: String,
        payload: PairingPayload,
        deviceLabel: String,
    ): Result<PairedSession> {
        val envId = resolveEnvironmentId(baseUrl, payload.environmentId).getOrElse { return Result.failure(it) }
        val requestPayload = json.encodeToString(
            PairExchangeRequestDto.serializer(),
            PairExchangeRequestDto(
                code = payload.pairingCodeOrToken.trim(),
                deviceLabel = deviceLabel.ifBlank { "Android" },
                env = envId,
                biometricPublicKey = biometricKeys.publicKeyBase64(),
            ),
        ).toByteArray(Charsets.UTF_8)
        val exchangeResponse = try {
            unauthenticatedApiService.exchangePairingCode(
                fullUrl = "$baseUrl/api/auth/pair/exchange",
                request = OneShotJsonRequestBody(requestPayload),
            )
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: IOException) {
            return Result.failure(PairingTransportFailures.classify(error, exchangeRequestStarted = true))
        } catch (error: Exception) {
            return Result.failure(
                PairingFailedException(PairingFailureReason.RESPONSE_LOST, error.message ?: "응답을 해석하지 못했습니다", exchangeRequestSent = true),
            )
        }

        if (!exchangeResponse.isSuccessful) {
            val rawError = runSuspendCatching { exchangeResponse.errorBody()?.string() }.getOrNull()
            return Result.failure(PairingTransportFailures.fromHttpError(exchangeResponse.code(), rawError))
        }
        val body = exchangeResponse.body()
            ?: return Result.failure(
                PairingFailedException(
                    PairingFailureReason.RESPONSE_LOST,
                    "연결 응답이 비어 있습니다 (HTTP ${exchangeResponse.code()})",
                    exchangeRequestSent = true,
                ),
            )
        return Result.success(
            PairedSession(
                bearerToken = body.sessionToken,
                scope = body.scope,
                environmentId = body.hostId.ifBlank { envId },
            ),
        )
    }

    private suspend fun resolveEnvironmentId(baseUrl: String, qrEnvironmentId: String?): Result<String> {
        val qrEnv = qrEnvironmentId?.trim()?.takeIf { it.isNotEmpty() }
        val probedEnvironmentId = try {
            val response = unauthenticatedApiService.getEnvironmentInfo("$baseUrl/.well-known/afdesk/environment")
            response.body()?.environmentId?.trim()?.takeIf { response.isSuccessful && it.isNotEmpty() }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: IOException) {
            return Result.failure(PairingTransportFailures.classify(error, exchangeRequestStarted = false))
        } catch (error: Exception) {
            null
        }
        if (qrEnv != null && probedEnvironmentId != null && qrEnv != probedEnvironmentId) {
            return Result.failure(
                PairingFailedException(
                    PairingFailureReason.ENVIRONMENT_MISMATCH,
                    "QR 환경 ID($qrEnv)가 호스트 환경 ID($probedEnvironmentId)와 다릅니다 (environment_mismatch)",
                    exchangeRequestSent = false,
                ),
            )
        }
        val envId = qrEnv
            ?: probedEnvironmentId
            ?: return Result.failure(
                PairingFailedException(PairingFailureReason.OTHER, "Mac의 환경 ID를 확인하지 못했습니다"),
            )
        return Result.success(envId)
    }

    override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult {
        vpnMonitor.refresh()
        val cleanBase = baseUrl.trimEnd('/')
        val started = System.currentTimeMillis()
        return runSuspendCatching {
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
        val env = runSuspendCatching {
            unauthenticatedApiService.getEnvironmentInfo("$cleanBase/.well-known/afdesk/environment").body()
        }.getOrNull()
        val health = runSuspendCatching { unauthenticatedApiService.probeHealth("$cleanBase/api/health").body() }.getOrNull()
        return HostPreview(
            environmentId = env?.environmentId?.takeIf { it.isNotBlank() },
            serverVersion = resolvePreviewServerVersion(
                healthVersion = health?.version,
                envVersion = env?.version,
                envServerVersion = env?.serverVersion,
            ),
            afVersion = env?.afVersion?.takeIf { it.isNotBlank() },
        )
    }

    internal companion object {
        private const val PLACEHOLDER_CRATE_VERSION = "0.1.0"

        internal fun resolvePreviewServerVersion(
            healthVersion: String?,
            envVersion: String?,
            envServerVersion: String?,
        ): String? =
            healthVersion?.trim()?.takeIf { it.isNotEmpty() }
                ?: envVersion?.trim()?.takeIf { it.isNotEmpty() }
                ?: envServerVersion?.trim()?.takeIf { it.isNotEmpty() && it != PLACEHOLDER_CRATE_VERSION }
    }

    override suspend fun activeBearerToken(): String? {
        val active = mutableActiveProfile.value ?: return null
        return store.readToken(active.id)
    }

    override suspend fun signOutActiveDevice(): Result<Unit> {
        val active = mutableActiveProfile.value ?: return Result.failure(IllegalStateException("연결된 Nara 호스트가 없습니다"))
        val response = runSuspendCatching { apiService.signOut() }.getOrElse { return Result.failure(it) }
        if (response.code() != 401 && !response.isSuccessful) {
            return Result.failure(IllegalStateException("연결 해제 요청 실패 (HTTP ${response.code()})"))
        }
        removeProfile(active.id)
        return Result.success(Unit)
    }
}
