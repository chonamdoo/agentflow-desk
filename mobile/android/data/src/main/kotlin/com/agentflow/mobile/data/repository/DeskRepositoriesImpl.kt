package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalDispatchOutcomeKind
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HostSessionKey
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.TextFidelity
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.ApiErrorDetailDto
import com.agentflow.mobile.core.network.dto.BiometricChallengeRequestDto
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.ResolveInboxRequestDto
import com.agentflow.mobile.core.network.dto.SignedTicketDispatchRequestDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.CompletionCheckMapper
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.LiveSurfaceCapabilityMapper
import com.agentflow.mobile.data.mapper.OutboundSendMapper
import com.agentflow.mobile.data.mapper.approvalsWithStoppedRuns
import com.agentflow.mobile.data.mapper.ParallelReviewMapper
import com.agentflow.mobile.data.mapper.PmWorkTasksMapper
import com.agentflow.mobile.data.mapper.SessionDerivedActionMapper
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.data.mapper.SideChatCapabilityMapper
import com.agentflow.mobile.data.mapper.mapProviderDirectory
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.repository.BiometricChallenge
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.DeskSnapshotRepository
import com.agentflow.mobile.domain.repository.EstopRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.InboxDismissResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.usecase.GenUiThread
import java.io.IOException
import java.security.MessageDigest
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.launch
import kotlinx.serialization.SerializationException
import retrofit2.Response

internal class SharedSnapshotFetcher<K : Any, C, V>(
    private val workScope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined),
    private val maxCacheEntries: Int = MAX_ETAG_CACHE_ENTRIES,
    private val maxCacheBytes: Long = Long.MAX_VALUE,
) {
    class CachedEntry<C>(
        val etag: String,
        val value: C,
        val weightBytes: Long,
    )

    private class Flight<K : Any, V>(
        val key: K,
        val epoch: Long,
        val deferred: CompletableDeferred<Result<V>> = CompletableDeferred(),
        var waiterCount: Int = 0,
        var job: Job? = null,
        var cancelled: Boolean = false,
    )

    private val lock = Any()
    private val etagCache = LinkedHashMap<K, CachedEntry<C>>(maxCacheEntries, 0.75f, true)
    private var activeFlight: Flight<K, V>? = null
    private var currentEpoch: Long = 0L

    fun invalidate() {
        synchronized(lock) {
            currentEpoch += 1L
            activeFlight = null
            etagCache.clear()
        }
    }

    fun currentEpoch(): Long = synchronized(lock) { currentEpoch }

    fun cachedEntryCount(): Int = synchronized(lock) { etagCache.size }

    fun readCachedEtag(key: K, expectedEpoch: Long): String? = synchronized(lock) {
        if (currentEpoch != expectedEpoch) return@synchronized null
        etagCache[key]?.etag
    }

    fun readCachedValue(key: K, expectedEpoch: Long): C? = synchronized(lock) {
        if (currentEpoch != expectedEpoch) return@synchronized null
        etagCache[key]?.value
    }

    fun readCachedEntry(key: K, expectedEpoch: Long): CachedEntry<C>? = synchronized(lock) {
        if (currentEpoch != expectedEpoch) return@synchronized null
        etagCache[key]
    }

    fun storeEtag(key: K, expectedEpoch: Long, etag: String, value: C, weightBytes: Long = 0L) {
        val cleanEtag = etag.trim()
        if (cleanEtag.isEmpty()) return
        synchronized(lock) {
            if (currentEpoch != expectedEpoch) return
            etagCache.remove(key)
            if (weightBytes > maxCacheBytes) return
            etagCache[key] = CachedEntry(etag = cleanEtag, value = value, weightBytes = weightBytes)
            while (etagCache.size > maxCacheEntries || etagCache.values.sumOf { it.weightBytes } > maxCacheBytes) {
                val eldest = etagCache.entries.iterator()
                if (!eldest.hasNext()) break
                eldest.next()
                eldest.remove()
            }
        }
    }

    fun clearEtagEntry(key: K) {
        synchronized(lock) {
            etagCache.remove(key)
        }
    }

    suspend fun fetch(
        key: K,
        forceFresh: Boolean = false,
        block: suspend (flightEpoch: Long) -> Result<V>,
    ): Result<V> {
        val flight: Flight<K, V>
        val shouldLaunch: Boolean
        synchronized(lock) {
            val current = activeFlight
            if (!forceFresh && current != null && !current.cancelled && !current.deferred.isCompleted &&
                current.key == key && current.epoch == currentEpoch
            ) {
                current.waiterCount += 1
                flight = current
                shouldLaunch = false
            } else {
                if (forceFresh || (current != null && current.key != key)) {
                    currentEpoch += 1L
                    activeFlight = null
                }
                val created = Flight<K, V>(
                    key = key,
                    epoch = currentEpoch,
                    waiterCount = 1,
                )
                activeFlight = created
                flight = created
                shouldLaunch = true
            }
        }
        if (shouldLaunch) {
            val launched = workScope.launch {
                val outcome = try {
                    block(flight.epoch)
                } catch (ce: CancellationException) {
                    synchronized(lock) {
                        if (activeFlight === flight) {
                            activeFlight = null
                        }
                    }
                    flight.deferred.cancel(ce)
                    throw ce
                } catch (t: Throwable) {
                    Result.failure(t)
                }
                synchronized(lock) {
                    if (activeFlight === flight) {
                        activeFlight = null
                    }
                }
                flight.deferred.complete(outcome)
            }
            val cancelNow = synchronized(lock) {
                flight.job = launched
                flight.cancelled
            }
            if (cancelNow) {
                launched.cancel()
            }
        }
        return try {
            flight.deferred.await()
        } catch (ce: CancellationException) {
            val jobToCancel: Job?
            synchronized(lock) {
                flight.waiterCount = (flight.waiterCount - 1).coerceAtLeast(0)
                if (flight.waiterCount == 0 && !flight.deferred.isCompleted && !flight.cancelled) {
                    flight.cancelled = true
                    if (activeFlight === flight) {
                        activeFlight = null
                    }
                    jobToCancel = flight.job
                } else {
                    jobToCancel = null
                }
            }
            if (jobToCancel != null) {
                jobToCancel.cancel(ce)
                flight.deferred.cancel(ce)
            }
            throw ce
        }
    }

    companion object {
        const val MAX_ETAG_CACHE_ENTRIES: Int = 4
    }
}

@Singleton
class SessionDetailCache @Inject constructor(private val registry: ActiveHostRegistry) {
    internal data class Key(val binding: HostBinding, val sessionId: String)

    internal val details = SharedSnapshotFetcher<Key, ProjectSessionDetail, Unit>(maxCacheBytes = MAX_DETAIL_BYTES)
    internal val cardStates = SharedSnapshotFetcher<HostBinding, Map<String, CardState>, Unit>(maxCacheEntries = 1)

    init {
        registry.addInvalidationListener {
            details.invalidate()
            cardStates.invalidate()
        }
    }

    internal fun binding(): HostBinding? = registry.snapshot()?.binding

    companion object {
        const val MAX_DETAIL_BYTES: Long = 16L * 1024L * 1024L
    }
}

internal suspend fun <K : Any, D, C> SharedSnapshotFetcher<K, C, Unit>.revalidate(
    key: K?,
    fetch: suspend () -> Response<D>,
    fetchIfNoneMatch: suspend (String) -> Response<D>,
    weigh: (Response<D>) -> Long = { 0L },
    decode: (Response<D>) -> C,
): C {
    if (key == null) return decode(fetch())
    val epoch = currentEpoch()
    val cached = readCachedEntry(key, epoch)
    val first = if (cached == null) fetch() else fetchIfNoneMatch(cached.etag)
    val notModified = cached != null && first.code() == 304
    if (cached != null && notModified && currentEpoch() == epoch) return cached.value
    val response = if (notModified) fetch() else first
    val etag = response.headers()["ETag"]?.takeIf {
        it.isNotBlank() && response.isSuccessful && !response.raw().cacheControl.noStore
    }
    if (etag == null) clearEtagEntry(key)
    val value = decode(response)
    if (etag != null) storeEtag(key, epoch, etag, value, weigh(response))
    return value
}

@Singleton
class SnapshotRequestCoordinator internal constructor(
    registry: ActiveHostRegistry?,
    workScope: CoroutineScope,
) {
    @Inject
    constructor(registry: ActiveHostRegistry) : this(
        registry = registry,
        workScope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
    )

    constructor() : this(
        registry = null,
        workScope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined),
    )

    internal data class SnapshotCacheKey(
        val hostKey: HostSessionKey,
        val scope: String,
        val tokenHash: String,
        val url: String,
    )

    internal val fetcher = SharedSnapshotFetcher<SnapshotCacheKey, SnapshotResponseDto, DeskSnapshot>(
        workScope = workScope,
    )

    init {
        registry?.addInvalidationListener {
            invalidateAll()
        }
    }

    fun invalidateAll() {
        fetcher.invalidate()
    }

    fun invalidateForMutation() {
        fetcher.invalidate()
    }

    internal fun buildKey(host: HostProfile, bearerToken: String?, url: String = SNAPSHOT_URL_PATH): SnapshotCacheKey =
        SnapshotCacheKey(
            hostKey = host.toSessionKey(),
            scope = host.scope,
            tokenHash = hashToken(bearerToken),
            url = url,
        )

    private fun hashToken(token: String?): String {
        if (token.isNullOrEmpty()) return ""
        val digest = MessageDigest.getInstance("SHA-256").digest(token.toByteArray(Charsets.UTF_8))
        return buildString(digest.size * 2) {
            for (byte in digest) {
                val value = byte.toInt() and 0xFF
                append(HEX_CHARS[value ushr 4])
                append(HEX_CHARS[value and 0x0F])
            }
        }
    }

    companion object {
        const val SNAPSHOT_URL_PATH: String = "/api/snapshot"
        private const val HEX_CHARS: String = "0123456789abcdef"
    }
}

@Singleton
class DeskSnapshotRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
    private val approvalFeedStore: ApprovalFeedStateStore,
    private val dispatchLedger: ApprovalDispatchLedger,
    private val snapshotCoordinator: SnapshotRequestCoordinator,
) : DeskSnapshotRepository {

    constructor(
        hostRepository: HostConnectionRepository,
        apiService: AgentFlowApiService,
        approvalFeedStore: ApprovalFeedStateStore,
        dispatchLedger: ApprovalDispatchLedger,
    ) : this(
        hostRepository = hostRepository,
        apiService = apiService,
        approvalFeedStore = approvalFeedStore,
        dispatchLedger = dispatchLedger,
        snapshotCoordinator = SnapshotRequestCoordinator(),
    )

    constructor(
        hostRepository: HostConnectionRepository,
        apiService: AgentFlowApiService,
    ) : this(
        hostRepository = hostRepository,
        apiService = apiService,
        approvalFeedStore = ApprovalFeedStateStore(),
        dispatchLedger = ApprovalDispatchLedger(),
        snapshotCoordinator = SnapshotRequestCoordinator(),
    )

    internal fun invalidateForHostChange() {
        snapshotCoordinator.invalidateAll()
    }

    internal fun cachedEtagCount(): Int = snapshotCoordinator.fetcher.cachedEntryCount()

    override suspend fun dismissInboxItems(ids: List<String>): Result<InboxDismissResult> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("보기만 권한에서는 알림을 정리할 수 없어요.")
        }
        val cleanIds = ids.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        if (cleanIds.isEmpty()) return@runSuspendCatching InboxDismissResult(updated = 0)
        val response = apiService.dismissInboxItems(
            com.agentflow.mobile.core.network.dto.DismissInboxRequestDto(ids = cleanIds),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            val fallback = when (response.code()) {
                403 -> "이 알림을 정리할 권한이 없어요."
                else -> "알림을 정리하지 못했어요 (HTTP ${response.code()})"
            }
            throw IllegalStateException(err?.message?.takeIf { it.isNotBlank() } ?: fallback)
        }
        snapshotCoordinator.invalidateForMutation()
        InboxDismissResult(updated = body.updated, skippedAfIds = body.skippedAfIds)
    }

    override suspend fun fetchSnapshot(): Result<DeskSnapshot> = fetchSnapshot(forceFresh = false)

    override suspend fun fetchSnapshot(forceFresh: Boolean): Result<DeskSnapshot> {
        val requestHost = hostRepository.activeProfile.value
            ?: return Result.failure(HostNotConnectedException())
        val bearerToken = hostRepository.activeBearerToken()
        val verifiedHost = hostRepository.activeProfile.value
            ?: return Result.failure(HostNotConnectedException())
        val effectiveToken = if (verifiedHost == requestHost) {
            bearerToken
        } else {
            hostRepository.activeBearerToken()
        }
        val finalHost = hostRepository.activeProfile.value
            ?: return Result.failure(HostNotConnectedException())
        val finalToken = if (finalHost == verifiedHost) effectiveToken else hostRepository.activeBearerToken()
        val cacheKey = snapshotCoordinator.buildKey(finalHost, finalToken)
        return snapshotCoordinator.fetcher.fetch(cacheKey, forceFresh = forceFresh) { flightEpoch ->
            fetchSnapshotNetwork(finalHost, cacheKey, flightEpoch)
        }
    }

    private suspend fun fetchSnapshotNetwork(
        requestHost: HostProfile,
        cacheKey: SnapshotRequestCoordinator.SnapshotCacheKey,
        flightEpoch: Long,
    ): Result<DeskSnapshot> {
        val sessionKey = requestHost.toSessionKey()
        val generation = approvalFeedStore.nextGeneration()
        val ledgerGeneration = dispatchLedger.currentGeneration()
        return try {
            val cachedEtag = snapshotCoordinator.fetcher.readCachedEtag(cacheKey, flightEpoch)
            val initialRes = try {
                if (cachedEtag != null) {
                    apiService.getSnapshotIfNoneMatch(cachedEtag)
                } else {
                    apiService.getSnapshot()
                }
            } catch (ce: CancellationException) {
                throw ce
            } catch (io: IOException) {
                recordFeedIfActive(
                    requestHost = requestHost,
                    sessionKey = sessionKey,
                    generation = generation,
                    feedState = ApprovalFeedState.Error(
                        kind = ApprovalReadFailureKind.OFFLINE,
                        message = "서버에 연결할 수 없어 승인 요청을 확인하지 못했습니다. 연결을 확인하고 다시 시도하세요.",
                    ),
                )
                throw io
            } catch (ser: SerializationException) {
                recordFeedIfActive(
                    requestHost = requestHost,
                    sessionKey = sessionKey,
                    generation = generation,
                    feedState = ApprovalFeedState.Error(
                        kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
                        message = "스냅샷 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.",
                    ),
                )
                throw ser
            } catch (arg: IllegalArgumentException) {
                recordFeedIfActive(
                    requestHost = requestHost,
                    sessionKey = sessionKey,
                    generation = generation,
                    feedState = ApprovalFeedState.Error(
                        kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
                        message = "스냅샷 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.",
                    ),
                )
                throw arg
            }
            val resolvedBodyFromNotModified: SnapshotResponseDto?
            val snapRes: retrofit2.Response<SnapshotResponseDto>
            if (initialRes.code() == 304 && cachedEtag != null) {
                val cachedBody = snapshotCoordinator.fetcher.readCachedValue(cacheKey, flightEpoch)
                if (cachedBody != null) {
                    resolvedBodyFromNotModified = cachedBody
                    snapRes = initialRes
                } else {
                    resolvedBodyFromNotModified = null
                    snapRes = apiService.getSnapshot()
                }
            } else {
                resolvedBodyFromNotModified = null
                snapRes = initialRes
            }
            if (snapRes.code() == 401) {
                snapshotCoordinator.invalidateAll()
                if (isStillActiveHost(requestHost)) {
                    approvalFeedStore.clearForSession(sessionKey)
                }
                throw UnauthorizedSessionException()
            }
            if (resolvedBodyFromNotModified == null && !snapRes.isSuccessful) {
                val message = "스냅샷 조회 실패 (HTTP ${snapRes.code()})"
                recordFeedIfActive(
                    requestHost = requestHost,
                    sessionKey = sessionKey,
                    generation = generation,
                    feedState = ApprovalFeedState.Error(
                        kind = if (snapRes.code() == 403) ApprovalReadFailureKind.FORBIDDEN else ApprovalReadFailureKind.SERVER_ERROR,
                        message = message,
                        httpStatus = snapRes.code(),
                    ),
                )
                throw IllegalStateException(message)
            }
            val snapBody = resolvedBodyFromNotModified ?: snapRes.body() ?: run {
                val message = "스냅샷 본문이 비어 있습니다"
                recordFeedIfActive(
                    requestHost = requestHost,
                    sessionKey = sessionKey,
                    generation = generation,
                    feedState = ApprovalFeedState.Error(
                        kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
                        message = message,
                        httpStatus = snapRes.code(),
                    ),
                )
                throw IllegalStateException(message)
            }
            if (resolvedBodyFromNotModified == null && snapRes.isSuccessful) {
                val responseEtag = snapRes.headers()["ETag"]?.trim()?.takeIf { it.isNotEmpty() }
                if (responseEtag != null && isStillActiveHost(requestHost)) {
                    snapshotCoordinator.fetcher.storeEtag(cacheKey, flightEpoch, responseEtag, snapBody)
                }
            }
            val (botsRes, approvalFeedState, approvalsBody, statusRes, roomsRes) = coroutineScope {
                val botsDeferred = async { runSuspendCatching { apiService.getBots() }.getOrNull() }
                val approvalsDeferred = async { readApprovalFeed(requestHost, sessionKey) }
                val statusDeferred = async { runSuspendCatching { apiService.getBotsStatus() }.getOrNull() }
                val roomsDeferred = async { runSuspendCatching { apiService.getRooms() }.getOrNull() }
                val (feedState, feedBody) = approvalsDeferred.await()
                val loadedApprovals = (feedState as? ApprovalFeedState.Loaded)?.items.orEmpty()
                if (isStillActiveHost(requestHost)) {
                    approvalFeedStore.record(sessionKey, generation, feedState)
                    if (feedState is ApprovalFeedState.Loaded) {
                        dispatchLedger.reconcileAuthoritativePending(
                            pendingIds = loadedApprovals.mapTo(mutableSetOf()) { it.approvalId },
                            expectedGeneration = ledgerGeneration,
                        )
                    }
                }
                SnapshotReads(
                    botsRes = botsDeferred.await(),
                    approvalFeedState = feedState,
                    approvalsBody = feedBody,
                    statusRes = statusDeferred.await(),
                    roomsRes = roomsDeferred.await(),
                )
            }
            val approvals = (approvalFeedState as? ApprovalFeedState.Loaded)?.items.orEmpty()
            val status = statusRes?.body()
            val estopActive = status?.estop ?: approvalsBody?.estop ?: false
            val bots = botsRes?.body()?.bots.orEmpty()
                .filterNot { it.state.equals("archived", ignoreCase = true) }
                .map { dto ->
                    DeskMappers.mapBot(dto).let { bot ->
                        bot.copy(characterState = DeskMappers.mapCharacterState(bot.cardState, estopActive))
                    }
                }

            val parallelReviewAvailable = ParallelReviewMapper.isParallelReviewAvailable(snapBody.capabilities)
            val sideChatAvailable = SideChatCapabilityMapper.isAvailable(snapBody.capabilities)
            val derivedCaps = SessionDerivedActionMapper.mapCapabilities(snapBody.capabilities)
            Result.success(
                DeskSnapshot(
                    serverVersion = snapBody.serverVersion,
                    generatedAt = snapBody.generatedAt,
                    estop = EstopState(
                        active = estopActive,
                        containmentGrade = status?.guaranteeGrade?.takeIf { it.isNotBlank() },
                        updatedAtEpochMs = System.currentTimeMillis(),
                    ),
                    bots = bots,
                    approvals = approvals,
                    rooms = roomsRes?.body()?.let { body ->
                        body.rooms.ifEmpty { body.items }
                    }.orEmpty().map(DeskMappers::mapRoom),
                    boardCards = DeskMappers.mapBoard(
                        af = snapBody.af,
                        approvals = approvals,
                        nowMs = System.currentTimeMillis(),
                        parallelReviewAvailable = parallelReviewAvailable,
                        inbox = snapBody.inbox,
                    ),
                    notifications = snapBody.inbox.map(DeskMappers::mapNotification),
                    evidence = DeskMappers.mapEvidenceTargets(
                        af = snapBody.af,
                        sessions = snapBody.sessions,
                        parallelReviewAvailable = parallelReviewAvailable,
                    ),
                    orchestratorSessionId = snapBody.roleSessions?.orchestrator,
                    hostMode = HostMode.fromWire(snapBody.hostMode),
                    projects = DeskMappers.mapRegisteredProjects(snapBody.projects, snapBody.sessions, snapBody.af),
                    knownSessionIds = DeskMappers.mapKnownSessionIds(snapBody.sessions),
                    followupsEnabled = snapBody.settings?.followups?.enabled ?: true,
                    followupsSendOnClick = snapBody.settings?.followups?.sendOnClick ?: false,
                    favoriteModels = snapBody.settings?.models?.favorites.orEmpty().mapNotNull(::favoriteModelOf).toSet(),
                    modelPreferences = com.agentflow.mobile.core.model.ModelPreferences(
                        hidden = snapBody.settings?.models?.hidden.orEmpty().entries
                            .mapNotNull { (provider, ids) ->
                                val cleanProvider = provider.trim().lowercase()
                                val cleanIds = ids.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
                                if (cleanProvider.isEmpty() || cleanIds.isEmpty()) null else cleanProvider to cleanIds
                            }
                            .toMap(),
                    ),
                    approvalFeedState = approvalFeedState,
                    parallelReviewAvailable = parallelReviewAvailable,
                    sideChatAvailable = sideChatAvailable,
                    projectMaterialsAvailable = snapBody.capabilities?.takeIf { it.schema == 1 }
                        ?.items?.get("projects.materials")?.state == "available",
                    projectModesAvailable = DeskMappers.isProjectModesAvailable(snapBody.capabilities),
                    completionChecksAvailable = CompletionCheckMapper.isAvailable(snapBody.capabilities),
                    liveSurfaceCapabilities = LiveSurfaceCapabilityMapper.map(snapBody.capabilities),
                    providers = mapProviderDirectory(snapBody.providers, snapBody.runner?.providers.orEmpty()),
                    sessionsCheckpointsAvailable = derivedCaps.supportsCheckpoints,
                    sessionsPromoteAvailable = derivedCaps.supportsPromote,
                    everydaySessions = SessionDerivedActionMapper.mapEverydaySessions(snapBody.sessions, snapBody.af),
                    projectlessSessions = DeskMappers.mapProjectlessSessions(snapBody.sessions, snapBody.af),
                    pmWorkTasksAvailable = PmWorkTasksMapper.isAvailable(snapBody.capabilities),
                    sessionSchedulesAvailable = com.agentflow.mobile.data.mapper.SessionOverviewMapper.isSessionSchedulesAvailable(snapBody.capabilities),
                    sessionsHandoffAvailable = DeskMappers.isSessionsHandoffAvailable(snapBody.capabilities),
                    sessionsAgentsAvailable = SessionOverviewMapper.isSessionAgentsAvailable(snapBody.capabilities),
                    remoteEncryptedAvailable = com.agentflow.mobile.core.network.remote.RemoteContinuityAvailabilityGate
                        .isCapabilityAvailable(
                            schema = snapBody.capabilities?.schema,
                            itemState = snapBody.capabilities?.items
                                ?.get(com.agentflow.mobile.core.network.remote.REMOTE_ENCRYPTED_CAPABILITY_ID)
                                ?.state,
                        ),
                    remoteEncryptedState = snapBody.capabilities
                        ?.takeIf { it.schema == com.agentflow.mobile.core.network.remote.REMOTE_CAPABILITIES_SCHEMA }
                        ?.items
                        ?.get(com.agentflow.mobile.core.network.remote.REMOTE_ENCRYPTED_CAPABILITY_ID)
                        ?.state,
                    remoteEncryptedReason = snapBody.capabilities
                        ?.takeIf { it.schema == com.agentflow.mobile.core.network.remote.REMOTE_CAPABILITIES_SCHEMA }
                        ?.items
                        ?.get(com.agentflow.mobile.core.network.remote.REMOTE_ENCRYPTED_CAPABILITY_ID)
                        ?.reason,
                ),
            )
        } catch (ce: CancellationException) {
            throw ce
        } catch (t: Throwable) {
            if (t !is UnauthorizedSessionException && isStillActiveHost(requestHost)) {
                approvalFeedStore.recordFetchFailure(sessionKey, generation, fetchFailureFeedState(t))
            }
            Result.failure(t)
        }
    }

    override suspend fun resolveInboxItem(id: String, status: String): Result<Unit> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("보기만 권한에서는 알림을 처리할 수 없어요.")
        }
        val cleanId = id.trim()
        require(cleanId.isNotEmpty()) { "알림 식별자가 비어 있어요." }
        val cleanStatus = status.trim().lowercase()
        require(cleanStatus == "resolved" || cleanStatus == "dismissed") { "지원하지 않는 알림 상태예요." }
        val response = apiService.resolveInboxItem(cleanId, ResolveInboxRequestDto(status = cleanStatus))
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) {
            val detail = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                detail?.message?.takeIf { it.isNotBlank() }
                    ?: "알림을 처리하지 못했어요. (HTTP ${response.code()})",
            )
        }
        snapshotCoordinator.invalidateForMutation()
    }

    private data class SnapshotReads(
        val botsRes: retrofit2.Response<com.agentflow.mobile.core.network.dto.BotsListResponseDto>?,
        val approvalFeedState: ApprovalFeedState,
        val approvalsBody: BotApprovalsResponseDto?,
        val statusRes: retrofit2.Response<com.agentflow.mobile.core.network.dto.BotsStatusDto>?,
        val roomsRes: retrofit2.Response<com.agentflow.mobile.core.network.dto.RoomsResponseDto>?,
    )

    private fun fetchFailureFeedState(error: Throwable): ApprovalFeedState.Error = when (error) {
        is SerializationException, is IllegalArgumentException -> ApprovalFeedState.Error(
            kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
            message = "스냅샷 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.",
        )
        else -> ApprovalFeedState.Error(
            kind = ApprovalReadFailureKind.OFFLINE,
            message = "서버에 연결할 수 없어 승인 요청을 확인하지 못했습니다. 연결을 확인하고 다시 시도하세요.",
        )
    }

    private fun isStillActiveHost(requestHost: HostProfile): Boolean =
        hostRepository.activeProfile.value == requestHost

    private fun recordFeedIfActive(
        requestHost: HostProfile,
        sessionKey: HostSessionKey,
        generation: Long,
        feedState: ApprovalFeedState,
    ) {
        if (isStillActiveHost(requestHost)) {
            approvalFeedStore.record(sessionKey, generation, feedState)
        }
    }

    private suspend fun readApprovalFeed(
        requestHost: HostProfile,
        sessionKey: HostSessionKey,
    ): Pair<ApprovalFeedState, BotApprovalsResponseDto?> {
        val response = try {
            apiService.getBotApprovals()
        } catch (ce: CancellationException) {
            throw ce
        } catch (_: IOException) {
            return ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.OFFLINE,
                message = "서버에 연결할 수 없어 승인 요청을 확인하지 못했습니다. 연결을 확인하고 다시 시도하세요.",
            ) to null
        } catch (_: SerializationException) {
            return ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
                message = "승인 요청 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.",
            ) to null
        } catch (_: IllegalArgumentException) {
            return ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
                message = "승인 요청 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요.",
            ) to null
        }
        val httpCode = response.code()
        if (httpCode == 401) {
            if (isStillActiveHost(requestHost)) {
                approvalFeedStore.clearForSession(sessionKey)
            }
            throw UnauthorizedSessionException()
        }
        if (httpCode == 403) {
            return ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.FORBIDDEN,
                message = "승인 요청을 볼 권한이 없습니다. 연결된 기기의 권한을 확인하세요.",
                httpStatus = 403,
            ) to null
        }
        if (!response.isSuccessful) {
            return ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.SERVER_ERROR,
                message = "서버 오류로 승인 요청을 불러오지 못했습니다 (HTTP $httpCode). 잠시 후 다시 시도하세요.",
                httpStatus = httpCode,
            ) to null
        }
        val body = response.body() ?: return ApprovalFeedState.Error(
            kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
            message = "승인 요청 응답 본문이 비어 있습니다. 잠시 후 다시 시도하세요.",
            httpStatus = httpCode,
        ) to null
        val validPending = body.approvals.all { dto ->
            dto.approvalId.isNotBlank() && dto.status == "pending"
        }
        if (!validPending) {
            return ApprovalFeedState.Error(
                kind = ApprovalReadFailureKind.MALFORMED_RESPONSE,
                message = "승인 요청 목록에 해석할 수 없는 항목이 포함되어 있습니다. 잠시 후 다시 시도하세요.",
                httpStatus = httpCode,
            ) to null
        }
        return ApprovalFeedState.Loaded(approvalsWithStoppedRuns(body) + OutboundSendMapper.approvedButUnsent(body)) to body
    }
}

@Singleton
class ApprovalRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
    private val signer: BiometricSigner,
    private val dispatchLedger: ApprovalDispatchLedger,
    private val snapshotCoordinator: SnapshotRequestCoordinator,
) : ApprovalRepository {

    constructor(
        hostRepository: HostConnectionRepository,
        apiService: AgentFlowApiService,
        signer: BiometricSigner,
        dispatchLedger: ApprovalDispatchLedger,
    ) : this(
        hostRepository = hostRepository,
        apiService = apiService,
        signer = signer,
        dispatchLedger = dispatchLedger,
        snapshotCoordinator = SnapshotRequestCoordinator(),
    )

    constructor(
        hostRepository: HostConnectionRepository,
        apiService: AgentFlowApiService,
        signer: BiometricSigner,
    ) : this(
        hostRepository = hostRepository,
        apiService = apiService,
        signer = signer,
        dispatchLedger = ApprovalDispatchLedger(),
        snapshotCoordinator = SnapshotRequestCoordinator(),
    )

    override suspend fun resolveApproval(decision: ApprovalDecision): Result<ApprovalOutcome> {
        val action = if (decision.scope == ApprovalScopeChoice.REJECT) "deny" else "approve"
        val requestHost = hostRepository.activeProfile.value
        val entryGeneration = dispatchLedger.currentGeneration()
        if (requestHost == null) {
            dispatchLedger.recordBlockedBeforeDispatch(
                approvalId = decision.approvalId,
                action = action,
                nextState = ApprovalLifecycleState.REFUSED,
                errorCode = "host_not_connected",
                expectedGeneration = entryGeneration,
            )
            return Result.success(
                refused(
                    decision.approvalId,
                    "거부 — 연결된 Nara 호스트가 없어 승인 동사를 전송하지 않았습니다",
                ),
            )
        }
        if (!MobileScope.isMobileOwner(requestHost.scope)) {
            dispatchLedger.recordBlockedBeforeDispatch(
                approvalId = decision.approvalId,
                action = action,
                nextState = ApprovalLifecycleState.REFUSED,
                httpStatus = 403,
                errorCode = "mobile_readonly",
                expectedGeneration = entryGeneration,
            )
            return Result.success(
                refused(
                    decision.approvalId,
                    "거부 (읽기 전용 모바일 세션 · mobile_readonly) — 승인 권한이 있는 모바일 세션이 필요합니다",
                ),
            )
        }
        decision.stoppedRun?.let { stopped ->
            return cancelStoppedRun(apiService, dispatchLedger, decision, stopped).also { res ->
                if (res.getOrNull()?.accepted == true) {
                    snapshotCoordinator.invalidateForMutation()
                }
            }
        }
        val normalizedDigest = decision.payloadSha256.trim().lowercase()
        if (!SHA256_HEX_REGEX.matches(normalizedDigest) || decision.policyEpoch < 1) {
            dispatchLedger.recordBlockedBeforeDispatch(
                approvalId = decision.approvalId,
                action = action,
                nextState = ApprovalLifecycleState.REFUSED,
                errorCode = "invalid_digest_or_epoch",
                expectedGeneration = entryGeneration,
            )
            return Result.success(
                refused(
                    decision.approvalId,
                    "거부 — 서명 티켓 발급에 필요한 payloadSha256 또는 policyEpoch가 유효하지 않습니다",
                ),
            )
        }
        val flightGeneration = dispatchLedger.tryBeginFlightForGeneration(decision.approvalId)
        if (flightGeneration == null) {
            dispatchLedger.recordBlockedBeforeDispatch(
                approvalId = decision.approvalId,
                action = action,
                nextState = null,
                errorCode = "concurrent_decision_in_flight",
                expectedGeneration = entryGeneration,
            )
            return Result.success(
                ApprovalOutcome(
                    approvalId = decision.approvalId,
                    accepted = false,
                    exitCode = AfExitCode.BUSY,
                    awaitingSnapshot = false,
                    detail = "거부 — 이미 처리 중인 승인 요청입니다 (중복 전송 차단)",
                ),
            )
        }
        var dispatchRecordId: Long? = null
        var flightSettled = false
        return try {
            val issueResponse = apiService.issueBotTicket(
                IssueBotTicketRequestDto(
                    approvalId = decision.approvalId,
                    cardId = decision.cardId?.trim()?.takeIf { it.isNotEmpty() },
                    action = action,
                    payloadSha256 = normalizedDigest,
                    policyEpoch = decision.policyEpoch,
                ),
            )
            val signedTicket = issueResponse.body()?.ticket
            if (!issueResponse.isSuccessful || signedTicket == null) {
                val errorDetail = parseApiError(issueResponse.errorBody()?.string())
                val code = errorDetail?.code?.trim()?.takeIf { it.isNotEmpty() }
                dispatchLedger.recordBlockedBeforeDispatch(
                    approvalId = decision.approvalId,
                    action = action,
                    nextState = nextFailureState(code),
                    httpStatus = issueResponse.code(),
                    errorCode = code,
                    releaseFlight = true,
                    expectedGeneration = flightGeneration,
                )
                flightSettled = true
                return Result.success(
                    mapFailureOutcome(
                        approvalId = decision.approvalId,
                        httpCode = issueResponse.code(),
                        stageLabel = "서명 티켓 발급",
                        errorDetail = errorDetail,
                    ),
                )
            }

            var challengeId: String? = null
            var signature: String? = null
            if (action == "approve" && decision.needsBiometricChallenge) {
                val challengeResponse = apiService.requestBiometricChallenge(BiometricChallengeRequestDto(signedTicket.ticketId))
                val challenge = challengeResponse.body()?.takeIf { challengeResponse.isSuccessful && it.biometricChallengeId.isNotBlank() }
                if (challenge == null) {
                    val errorDetail = parseApiError(challengeResponse.errorBody()?.string())
                    val code = errorDetail?.code?.trim()?.takeIf { it.isNotEmpty() }
                    dispatchLedger.recordBlockedBeforeDispatch(
                        approvalId = decision.approvalId,
                        action = action,
                        nextState = nextFailureState(code),
                        httpStatus = challengeResponse.code(),
                        errorCode = code,
                        releaseFlight = true,
                        expectedGeneration = flightGeneration,
                    )
                    flightSettled = true
                    return Result.success(
                        mapFailureOutcome(
                            approvalId = decision.approvalId,
                            httpCode = challengeResponse.code(),
                            stageLabel = "생체 인증 확인 요청",
                            errorDetail = errorDetail,
                        ),
                    )
                }
                if (challenge.signingPayload.isBlank()) {
                    dispatchLedger.recordBlockedBeforeDispatch(
                        approvalId = decision.approvalId,
                        action = action,
                        nextState = ApprovalLifecycleState.REFUSED,
                        errorCode = "missing_signing_payload",
                        releaseFlight = true,
                        expectedGeneration = flightGeneration,
                    )
                    flightSettled = true
                    return Result.success(
                        refused(decision.approvalId, "거부 — 서버가 서명할 내용을 보내지 않아 승인을 보내지 않았습니다"),
                    )
                }
                signature = signer.sign(BiometricSignRequest("지문 인증", decision.biometricPrompt, challenge.signingPayload))
                    .getOrElse {
                        dispatchLedger.recordBlockedBeforeDispatch(
                            approvalId = decision.approvalId,
                            action = action,
                            nextState = ApprovalLifecycleState.REFUSED,
                            errorCode = "biometric_cancelled",
                            releaseFlight = true,
                            expectedGeneration = flightGeneration,
                        )
                        flightSettled = true
                        return Result.success(
                            refused(
                                decision.approvalId,
                                "거부 — ${it.message ?: "지문 인증을 마치지 못했습니다"} · 승인을 보내지 않았습니다",
                            ),
                        )
                    }
                challengeId = challenge.biometricChallengeId
            }
            val reason = decision.rejectionReason
                ?.trim()
                ?.takeIf { action == "deny" && it.isNotEmpty() }
                ?.let { TextFidelity.truncateCodepoints(it, MAX_REASON_CHARS) }

            if (hostRepository.activeProfile.value != requestHost) {
                dispatchLedger.recordBlockedBeforeDispatch(
                    approvalId = decision.approvalId,
                    action = action,
                    nextState = ApprovalLifecycleState.REFUSED,
                    errorCode = "host_session_changed",
                    releaseFlight = true,
                    expectedGeneration = flightGeneration,
                )
                flightSettled = true
                return Result.success(
                    refused(decision.approvalId, "거부 — 호스트 연결이 변경되어 승인을 전송하지 않았습니다"),
                )
            }

            val recordId = dispatchLedger.beginNetworkDispatchForGeneration(
                approvalId = decision.approvalId,
                action = action,
                expectedGeneration = flightGeneration,
            )
            if (recordId == null) {
                flightSettled = true
                return Result.success(
                    refused(decision.approvalId, "거부 — 호스트 세션이 초기화되어 승인을 전송하지 않았습니다"),
                )
            }
            dispatchRecordId = recordId
            val dispatchResponse = apiService.dispatchBotTicket(
                SignedTicketDispatchRequestDto(
                    kind = "ticket",
                    ticket = signedTicket,
                    reason = reason,
                    biometricChallengeId = challengeId,
                    biometricSignature = signature,
                ),
            )
            if (dispatchResponse.isSuccessful) {
                dispatchLedger.completeNetworkDispatch(
                    recordId = recordId,
                    approvalId = decision.approvalId,
                    outcome = ApprovalDispatchOutcomeKind.ACCEPTED,
                    httpStatus = dispatchResponse.code(),
                    errorCode = null,
                    nextState = ApprovalLifecycleState.ACCEPTED_AWAITING_SNAPSHOT,
                    expectedGeneration = flightGeneration,
                )
                flightSettled = true
                snapshotCoordinator.invalidateForMutation()
                Result.success(
                    ApprovalOutcome(
                        approvalId = decision.approvalId,
                        accepted = true,
                        exitCode = AfExitCode.OK,
                        awaitingSnapshot = true,
                        detail = acceptedDetail(reason, dispatchResponse.body()?.reworkInstructionRecorded == true),
                    ),
                )
            } else {
                val errorDetail = parseApiError(dispatchResponse.errorBody()?.string())
                val code = errorDetail?.code?.trim()?.takeIf { it.isNotEmpty() }
                dispatchLedger.completeNetworkDispatch(
                    recordId = recordId,
                    approvalId = decision.approvalId,
                    outcome = ApprovalDispatchOutcomeKind.REJECTED_BY_SERVER,
                    httpStatus = dispatchResponse.code(),
                    errorCode = code,
                    nextState = nextFailureState(code),
                    expectedGeneration = flightGeneration,
                )
                flightSettled = true
                Result.success(
                    mapFailureOutcome(
                        approvalId = decision.approvalId,
                        httpCode = dispatchResponse.code(),
                        stageLabel = "승인 티켓 전달",
                        errorDetail = errorDetail,
                    ),
                )
            }
        } catch (ce: CancellationException) {
            val activeRecordId = dispatchRecordId
            if (!flightSettled) {
                if (activeRecordId != null) {
                    dispatchLedger.completeNetworkDispatch(
                        recordId = activeRecordId,
                        approvalId = decision.approvalId,
                        outcome = ApprovalDispatchOutcomeKind.AMBIGUOUS_NETWORK_ERROR,
                        httpStatus = null,
                        errorCode = "cancelled_after_dispatch",
                        nextState = ApprovalLifecycleState.REFUSED,
                        expectedGeneration = flightGeneration,
                    )
                } else {
                    dispatchLedger.releaseFlightOnException(decision.approvalId, flightGeneration)
                }
                flightSettled = true
            }
            throw ce
        } catch (t: Throwable) {
            val activeRecordId = dispatchRecordId
            if (!flightSettled) {
                if (activeRecordId != null) {
                    dispatchLedger.completeNetworkDispatch(
                        recordId = activeRecordId,
                        approvalId = decision.approvalId,
                        outcome = ApprovalDispatchOutcomeKind.AMBIGUOUS_NETWORK_ERROR,
                        httpStatus = null,
                        errorCode = t::class.simpleName ?: "network_error",
                        nextState = ApprovalLifecycleState.REFUSED,
                        expectedGeneration = flightGeneration,
                    )
                } else {
                    dispatchLedger.releaseFlightOnException(decision.approvalId, flightGeneration)
                }
                flightSettled = true
            }
            Result.failure(t)
        } finally {
            if (!flightSettled) {
                dispatchLedger.releaseFlightOnException(decision.approvalId, flightGeneration)
            }
        }
    }

    private fun nextFailureState(errorCode: String?): ApprovalLifecycleState =
        if (errorCode in TERMINAL_CONFLICT_CODES) {
            ApprovalLifecycleState.TERMINAL_CONFLICT
        } else {
            ApprovalLifecycleState.REFUSED
        }

    private fun refused(approvalId: String, detail: String) = ApprovalOutcome(
        approvalId = approvalId,
        accepted = false,
        exitCode = AfExitCode.REFUSED,
        awaitingSnapshot = false,
        detail = detail,
    )

    /** A deny reason is reported as delivered only when the host says it stored it as a rework instruction. */
    private fun acceptedDetail(reason: String?, reworkRecorded: Boolean): String = when {
        reason == null -> "접수됨 · 다음 스냅샷 대기"
        reworkRecorded -> "접수됨 · 거절 이유를 재작업 지시로 전달했습니다 · 다음 스냅샷 대기"
        else -> "접수됨 · 거절 이유는 전달되지 않았습니다 (이어갈 작업 없음) · 다음 스냅샷 대기"
    }

    private fun mapFailureOutcome(
        approvalId: String,
        httpCode: Int,
        stageLabel: String,
        errorDetail: ApiErrorDetailDto? = null,
    ): ApprovalOutcome = when (httpCode) {
        403, 404, 409, 410 -> {
            val code = errorDetail?.code?.trim()?.takeIf { it.isNotEmpty() }
            val serverMessage = errorDetail?.message?.trim()?.takeIf { it.isNotEmpty() }
            val detail = when (code) {
                "biometric_verification_required" ->
                    "거부 (생체 인증 필요 · biometric_verification_required) — 생체 인증 완료 후 다시 시도하세요"
                "biometric_key_missing" ->
                    "거부 (기기 키 미등록 · biometric_key_missing) — 설정에서 지문 인증을 등록하세요"
                "biometric_required" ->
                    "거부 (서명 확인 실패 · biometric_required) — 지문 인증을 다시 한 뒤 시도하세요"
                "forbidden", "mobile_readonly", "mobile_scope_denied" ->
                    "거부 (읽기 전용 모바일 세션 · $code) — 승인 권한이 있는 모바일 세션이 필요합니다"
                "desktop_owner_required" ->
                    "거부 (데스크톱 소유자 권한 필요 · desktop_owner_required) — 데스크톱에서 실행해야 합니다"
                else -> if (code != null) {
                    val suffix = serverMessage ?: "요청한 일은 실행되지 않았습니다"
                    "거부 ($stageLabel HTTP $httpCode · $code) — $suffix"
                } else {
                    "거부 ($stageLabel HTTP $httpCode) — 요청한 일은 실행되지 않았습니다"
                }
            }
            ApprovalOutcome(
                approvalId = approvalId,
                accepted = false,
                exitCode = AfExitCode.REFUSED,
                awaitingSnapshot = false,
                detail = detail,
                errorCode = code,
            )
        }
        423, 429 -> ApprovalOutcome(
            approvalId = approvalId,
            accepted = false,
            exitCode = AfExitCode.BUSY,
            awaitingSnapshot = false,
            detail = "바쁨 ($stageLabel HTTP $httpCode) — 잠시 후 다시 시도하세요",
        )
        else -> ApprovalOutcome(
            approvalId = approvalId,
            accepted = false,
            exitCode = AfExitCode.IO_OR_CORRUPT,
            awaitingSnapshot = false,
            detail = "전송 오류 ($stageLabel HTTP $httpCode)",
        )
    }

    companion object {
        private val SHA256_HEX_REGEX = Regex("^[0-9a-f]{64}$")
        private const val MAX_REASON_CHARS = 2000
        private val TERMINAL_CONFLICT_CODES = setOf(
            "approval_not_pending",
            "approval_not_pending_or_expired",
            "approval_already_consumed",
            "approval_already_consumed_or_mismatched",
            "approval_epoch_mismatch",
            "ticket_already_consumed",
            "approval_expired",
            "approval_not_found",
        )
    }
}

@OptIn(ExperimentalCoroutinesApi::class)
@Singleton
class BotStreamRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val sseClient: AgUiSseClient,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
) : BotStreamRepository {

    private data class StreamSessionKey(
        val hostId: String,
        val baseUrl: String,
        val pairedAtEpochMs: Long,
        val agUiTemplate: String,
        val expired: Boolean,
    )

    override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> =
        observeBotStream(botId, runId) { true }

    override fun observeBotStream(thread: GenUiThread, runId: String?): Flow<AgUiStreamSignal> =
        observeBotStream(thread.botId, runId) { it.toSessionKey() == thread.host }

    private fun observeBotStream(
        botId: String,
        runId: String?,
        isExpectedHost: (HostProfile) -> Boolean,
    ): Flow<AgUiStreamSignal> =
        combine(hostRepository.activeProfile, sessionExpiry.epochs) { profile, _ ->
            profile?.let {
                StreamSessionKey(
                    hostId = it.id,
                    baseUrl = it.baseUrl,
                    pairedAtEpochMs = it.pairedAtEpochMs,
                    agUiTemplate = it.agUiTemplate,
                    expired = sessionExpiry.isExpired(it),
                ) to it
            }
        }
            .distinctUntilChangedBy { it?.first }
            .flatMapLatest { pair ->
                flow {
                    val (key, profile) = pair ?: run {
                        emit(
                            AgUiStreamSignal.StreamError(
                                message = "연결된 Nara 호스트가 없습니다. 연결 탭에서 Tailscale 호스트를 연결하세요.",
                                willRetry = false,
                            ),
                        )
                        emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                        return@flow
                    }
                    if (!isExpectedHost(profile)) {
                        emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                        return@flow
                    }
                    if (key.expired) {
                        emit(
                            AgUiStreamSignal.StreamError(
                                message = UnauthorizedSessionException().message.orEmpty(),
                                willRetry = false,
                            ),
                        )
                        emit(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                        return@flow
                    }
                    val token = hostRepository.activeBearerToken()
                    val endpoint = registry.snapshot()?.takeIf { it.baseUrl == profile.baseUrl }
                    emitAll(
                        sseClient.streamBot(
                            baseUrl = profile.baseUrl,
                            botId = botId,
                            bearerToken = token,
                            runId = runId,
                            template = profile.agUiTemplate,
                            configureRequest = { builder ->
                                if (endpoint != null) {
                                    builder.tag(HostBinding::class.java, endpoint.binding)
                                }
                            },
                            onUnauthorized = {
                                val current = hostRepository.activeProfile.value
                                val matchesActive = current != null &&
                                    current.id == profile.id &&
                                    current.baseUrl == profile.baseUrl &&
                                    current.pairedAtEpochMs == profile.pairedAtEpochMs
                                val matchesEndpoint = endpoint == null || registry.snapshot() === endpoint
                                if (matchesActive && matchesEndpoint) {
                                    endpoint?.let(registry::notifyUnauthorized)
                                    sessionExpiry.expire(profile)
                                }
                            },
                        ),
                    )
                }
            }
}

@Singleton
class EstopRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val apiService: AgentFlowApiService,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
    private val snapshotCoordinator: SnapshotRequestCoordinator,
) : EstopRepository {

    constructor(
        hostRepository: HostConnectionRepository,
        apiService: AgentFlowApiService,
        registry: ActiveHostRegistry,
        sessionExpiry: SessionExpiry,
    ) : this(hostRepository, apiService, registry, sessionExpiry, SnapshotRequestCoordinator())

    internal constructor(
        hostRepository: HostConnectionRepository,
        apiService: AgentFlowApiService,
    ) : this(hostRepository, apiService, ActiveHostRegistry(), SessionExpiry(), SnapshotRequestCoordinator())

    override suspend fun engage(reason: String): Result<EstopState> = runSuspendCatching {
        val (host, endpoint) = requireHostSession()
        val response = apiService.setBotEstop(EstopRequestDto(active = true, reason = reason))
        if (response.code() == 401) {
            expireIfCurrent(host, endpoint)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (response.isSuccessful && body != null) {
            snapshotCoordinator.invalidateForMutation()
            EstopState(active = body.estop, updatedAtEpochMs = System.currentTimeMillis())
        } else {
            throw IllegalStateException(estopFailure(response.code(), parseApiError(response.errorBody()?.string())?.code, "전체 봇 멈춤 요청 실패"))
        }
    }

    override suspend fun requestReleaseChallenge(): Result<BiometricChallenge> = runSuspendCatching {
        val (host, endpoint) = requireHostSession()
        val response = apiService.requestEstopReleaseChallenge()
        if (response.code() == 401) {
            expireIfCurrent(host, endpoint)
            throw UnauthorizedSessionException()
        }
        val body = response.body()?.takeIf { response.isSuccessful && it.biometricChallengeId.isNotBlank() }
        body?.let { BiometricChallenge(it.biometricChallengeId, it.signingPayload) } ?: throw IllegalStateException(
            estopFailure(response.code(), parseApiError(response.errorBody()?.string())?.code, "전체 봇 멈춤 해제 확인을 받지 못했습니다"),
        )
    }

    override suspend fun release(challengeId: String, signature: String, reason: String): Result<EstopState> = runSuspendCatching {
        val (host, endpoint) = requireHostSession()
        val response = apiService.setBotEstop(
            EstopRequestDto(
                active = false,
                reason = reason,
                biometricChallengeId = challengeId,
                biometricSignature = signature,
            ),
        )
        if (response.code() == 401) {
            expireIfCurrent(host, endpoint)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (response.isSuccessful && body != null) {
            snapshotCoordinator.invalidateForMutation()
            EstopState(active = body.estop, updatedAtEpochMs = System.currentTimeMillis())
        } else {
            throw IllegalStateException(estopFailure(response.code(), parseApiError(response.errorBody()?.string())?.code, "전체 봇 멈춤 해제 요청 실패"))
        }
    }

    private fun requireHostSession(): Pair<HostProfile, com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint?> {
        val active = hostRepository.activeProfile.value
            ?: throw IllegalStateException("연결된 Nara 호스트가 없어 전체 봇 멈춤 상태를 변경할 수 없습니다")
        if (sessionExpiry.isExpired(active)) throw UnauthorizedSessionException()
        val endpoint = registry.snapshot()?.takeIf { it.baseUrl == active.baseUrl }
        return active to endpoint
    }

    private fun expireIfCurrent(
        host: HostProfile,
        endpoint: com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint?,
    ) {
        val current = hostRepository.activeProfile.value
        val matchesHost = current != null &&
            current.id == host.id &&
            current.baseUrl == host.baseUrl &&
            current.pairedAtEpochMs == host.pairedAtEpochMs
        val matchesEndpoint = endpoint == null || registry.snapshot() === endpoint
        if (matchesHost && matchesEndpoint) {
            endpoint?.let(registry::notifyUnauthorized)
            sessionExpiry.expire(host)
        }
    }

    private fun estopFailure(httpCode: Int, code: String?, fallback: String): String = when (code) {
        "estop_not_active" -> "전체 봇 멈춤이 이미 해제돼 있습니다 ($code)"
        "release_challenge_mobile_only" -> "거부 — 해제는 페어링된 모바일 기기에서만 할 수 있습니다 ($code)"
        "biometric_verification_required", "biometric_required" -> "거부 — 서명이 확인되지 않아 멈춤을 유지합니다 ($code)"
        "biometric_key_missing" -> "거부 — 이 기기에 지문 인증 키가 등록돼 있지 않습니다. 설정에서 등록하세요 ($code)"
        "release_challenge_required" -> "거부 — 서버가 준 해제 확인이 없어 멈춤을 유지합니다 ($code)"
        "release_challenge_invalid" -> "거부 — 해제 확인이 만료됐거나 이미 쓰였습니다. 처음부터 다시 하세요 ($code)"
        "desktop_owner_required" -> "거부 — 전체 봇 멈춤 해제는 데스크톱 소유자 권한이 필요합니다 ($code)"
        "mobile_readonly", "mobile_scope_denied" -> "거부 (읽기 전용 모바일 세션 · $code)"
        else -> if (httpCode == 403) "거부 ($fallback · HTTP 403)" else "$fallback (HTTP $httpCode)"
    }
}
