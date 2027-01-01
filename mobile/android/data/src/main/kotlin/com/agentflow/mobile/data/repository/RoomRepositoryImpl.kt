package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.domain.repository.HeldExecutionState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.domain.repository.PendingRoomDelivery
import com.agentflow.mobile.domain.repository.RoomDeliveryContext
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import com.agentflow.mobile.domain.repository.RoomSubmission
import com.agentflow.mobile.domain.repository.RoomThreadSnapshot
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.util.UUID
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.CommitRoomCardRequestDto
import com.agentflow.mobile.core.network.dto.CreateRoomRequestDto
import com.agentflow.mobile.core.network.dto.PatchRoomRequestDto
import com.agentflow.mobile.core.network.dto.RoomReplyTargetDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.StopRoomRequestDto
import com.agentflow.mobile.core.model.RoomReplyProgress
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.remote.RemoteContinuityLifecycle
import com.agentflow.mobile.domain.repository.AccessForbiddenException
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.RoomEditConflict
import com.agentflow.mobile.domain.repository.RoomDetailObserver
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.isForbiddenScopeCode
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.withContext

@OptIn(ExperimentalCoroutinesApi::class)
@Singleton
class DeskRealtimeRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val realtimeClient: DeskRealtimeClient,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
) : DeskRealtimeRepository {

    private data class RealtimeSessionKey(
        val hostId: String,
        val baseUrl: String,
        val pairedAtEpochMs: Long,
        val scope: String,
        val expired: Boolean,
    )

    private data class BoundHostIdentity(
        val hostId: String,
        val normalizedBaseUrl: String,
        val pairedAtEpochMs: Long,
    )

    private val activeContinuityLock = Any()
    private var activeContinuity: RemoteContinuityLifecycle? = null
    private var activeHostIdentity: BoundHostIdentity? = null

    private fun bindContinuityForHost(
        hostId: String?,
        baseUrl: String? = null,
        pairedAtEpochMs: Long = 0L,
    ): RemoteContinuityLifecycle =
        synchronized(activeContinuityLock) {
            val existing = activeContinuity
            val normalizedBase = baseUrl?.trim()?.trimEnd('/').orEmpty()
            val nextIdentity = hostId?.let {
                BoundHostIdentity(
                    hostId = it,
                    normalizedBaseUrl = normalizedBase,
                    pairedAtEpochMs = pairedAtEpochMs,
                )
            }
            if (
                existing != null &&
                activeHostIdentity == nextIdentity &&
                !existing.snapshot().revoked
            ) {
                return existing
            }
            existing?.switchHost(nextHostId = hostId)
            val created = RemoteContinuityLifecycle(
                initialHostId = hostId,
                initialHostBaseUrl = baseUrl,
            )
            activeContinuity = created
            activeHostIdentity = nextIdentity
            realtimeClient.setContinuityListener(created)
            created
        }

    private fun handleUnpairedContinuity() {
        synchronized(activeContinuityLock) {
            val existing = activeContinuity
            if (activeHostIdentity == null && existing?.snapshot()?.revoked == true) {
                return
            }
            if (activeHostIdentity != null) {
                activeHostIdentity = null
                if (existing != null) {
                    existing.revokePermission()
                    return
                }
                val revoked = RemoteContinuityLifecycle(initialHostId = null).also {
                    it.revokePermission()
                }
                activeContinuity = revoked
                realtimeClient.setContinuityListener(revoked)
                return
            }
            if (existing == null) {
                val created = RemoteContinuityLifecycle(initialHostId = null)
                activeContinuity = created
                realtimeClient.setContinuityListener(created)
            }
        }
    }

    private fun revokeContinuityForHost(
        hostId: String,
        baseUrl: String,
        pairedAtEpochMs: Long,
    ) {
        synchronized(activeContinuityLock) {
            val existing = activeContinuity
            val normalizedBase = baseUrl.trim().trimEnd('/')
            val nextIdentity = BoundHostIdentity(
                hostId = hostId,
                normalizedBaseUrl = normalizedBase,
                pairedAtEpochMs = pairedAtEpochMs,
            )
            if (existing != null && activeHostIdentity == nextIdentity) {
                if (!existing.snapshot().revoked) {
                    existing.revokePermission()
                }
                return
            }
            existing?.switchHost(nextHostId = hostId)
            val revoked = RemoteContinuityLifecycle(
                initialHostId = hostId,
                initialHostBaseUrl = baseUrl,
            ).also { it.revokePermission() }
            activeContinuity = revoked
            activeHostIdentity = nextIdentity
            realtimeClient.setContinuityListener(revoked)
        }
    }

    override fun observeEvents(): Flow<DeskRealtimeEvent> =
        observeStream(includeDisconnects = false, publishConnectionId = false)

    override fun observePersonalEvents(): Flow<DeskRealtimeEvent> =
        observeStream(includeDisconnects = true, publishConnectionId = false).buffer(Channel.UNLIMITED)

    override fun observeSessionEvents(): Flow<DeskRealtimeEvent> =
        observeStream(includeDisconnects = true, publishConnectionId = true).buffer(Channel.UNLIMITED)

    private fun observeStream(
        includeDisconnects: Boolean,
        publishConnectionId: Boolean,
    ): Flow<DeskRealtimeEvent> =
        combine(hostRepository.activeProfile, sessionExpiry.epochs) { profile, _ ->
            profile?.let {
                RealtimeSessionKey(
                    hostId = it.id,
                    baseUrl = it.baseUrl,
                    pairedAtEpochMs = it.pairedAtEpochMs,
                    scope = it.scope,
                    expired = sessionExpiry.isExpired(it),
                ) to it
            }
        }
            .distinctUntilChangedBy { it?.first }
            .flatMapLatest { pair ->
                val (key, profile) = pair ?: return@flatMapLatest if (includeDisconnects) {
                    flow {
                        handleUnpairedContinuity()
                        realtimeClient.clearConnectionId()
                        emit(DeskRealtimeEvent.PersonalAccessRevoked(System.currentTimeMillis()))
                    }
                } else {
                    flow {
                        handleUnpairedContinuity()
                        realtimeClient.clearConnectionId()
                    }
                }
                if (key.expired) {
                    return@flatMapLatest if (includeDisconnects) {
                        flow {
                            revokeContinuityForHost(profile.id, profile.baseUrl, profile.pairedAtEpochMs)
                            realtimeClient.clearConnectionId()
                            emit(DeskRealtimeEvent.PersonalAccessRevoked(System.currentTimeMillis()))
                        }
                    } else {
                        flow {
                            revokeContinuityForHost(profile.id, profile.baseUrl, profile.pairedAtEpochMs)
                            realtimeClient.clearConnectionId()
                        }
                    }
                }
                flow {
                    val hostContinuity = bindContinuityForHost(profile.id, profile.baseUrl, profile.pairedAtEpochMs)
                    val token = hostRepository.activeBearerToken()
                    val endpoint = registry.snapshot()?.takeIf { it.baseUrl == profile.baseUrl }
                    val allowConnectionId = MobileScope.isMobileOwner(profile.scope)
                    if (!allowConnectionId) {
                        realtimeClient.clearConnectionId()
                    }
                    val onUnauthorized = {
                        val current = hostRepository.activeProfile.value
                        val matchesActive = current != null &&
                            current.id == profile.id &&
                            current.baseUrl == profile.baseUrl &&
                            current.pairedAtEpochMs == profile.pairedAtEpochMs
                        val matchesEndpoint = endpoint == null || registry.snapshot() === endpoint
                        if (matchesActive && matchesEndpoint) {
                            hostContinuity.revokePermission()
                            endpoint?.let(registry::notifyUnauthorized)
                            sessionExpiry.expire(profile)
                        }
                    }
                    emitAll(
                        if (publishConnectionId) {
                            realtimeClient.observeSessionEvents(
                                baseUrl = profile.baseUrl,
                                bearerToken = token,
                                binding = endpoint?.binding,
                                onUnauthorized = onUnauthorized,
                                allowConnectionId = allowConnectionId,
                            )
                        } else if (includeDisconnects) {
                            realtimeClient.observePersonalEvents(
                                baseUrl = profile.baseUrl,
                                bearerToken = token,
                                binding = endpoint?.binding,
                                onUnauthorized = onUnauthorized,
                                allowConnectionId = allowConnectionId,
                            )
                        } else {
                            realtimeClient.observeEvents(
                                baseUrl = profile.baseUrl,
                                bearerToken = token,
                                binding = endpoint?.binding,
                                onUnauthorized = onUnauthorized,
                                allowConnectionId = allowConnectionId,
                            )
                        },
                    )
                }
            }
}

@Singleton
class RoomRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val realtimeRepository: DeskRealtimeRepository,
    private val registry: ActiveHostRegistry,
    private val outbox: RoomOutbox,
    private val expiry: SessionExpiry,
    private val snapshotCoordinator: SnapshotRequestCoordinator,
) : RoomRepository {

    constructor(
        hostRepository: HostConnectionRepository,
        api: AgentFlowApiService,
        realtimeRepository: DeskRealtimeRepository,
        registry: ActiveHostRegistry,
        outbox: RoomOutbox,
        expiry: SessionExpiry,
    ) : this(hostRepository, api, realtimeRepository, registry, outbox, expiry, SnapshotRequestCoordinator())

    override suspend fun listRooms(): Result<List<RoomSummary>> = runSuspendCatching {
        val (active, snap) = requireConnectedSession()
        val response = api.getRooms()
        if (response.code() == 401) {
            expireIfCurrent(active, snap)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "그룹 대화 목록을 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        body.rooms.ifEmpty { body.items }.map(DeskMappers::mapRoom)
    }

    override suspend fun getRoom(roomId: String): Result<RoomSummary> = openThread(roomId).map { it.room }

    private fun endpoint() = (hostRepository.activeProfile.value ?: throw HostNotConnectedException()).let { host ->
        val endpoint = registry.snapshot()?.takeIf { it.baseUrl == host.baseUrl } ?: throw HostNotConnectedException()
        if (expiry.isExpired(host)) throw UnauthorizedSessionException()
        host to endpoint
    }

    private fun key(context: RoomDeliveryContext): RoomDeliveryKey {
        val (host, endpoint) = endpoint()
        val key = RoomDeliveryKey(host, endpoint, context.roomId, context.scope)
        if (key.context != context) throw HostNotConnectedException()
        return key
    }

    override fun isCurrentDelivery(context: RoomDeliveryContext): Boolean = runCatching { key(context) }.isSuccess

    override suspend fun checkHeldExecution(
        context: RoomDeliveryContext,
        id: String,
        resumeToken: String?,
    ): Result<HeldExecutionState> = runSuspendCatching {
        val (host, endpoint) = endpoint()
        if (!MobileScope.isMobileOwner(host.scope) ||
            RoomDeliveryKey(host, endpoint, context.roomId, context.scope).context != context
        ) throw HostNotConnectedException()
        val body = mapOf("roomSendScope" to context.scope, "clientMessageId" to id)
        val response = if (resumeToken == null) {
            api.roomDeliveryStatus(context.roomId, body, endpoint.binding)
        } else {
            require(resumeToken.isNotBlank())
            api.resumeRoomDelivery(context.roomId, body + ("resumeToken" to resumeToken), endpoint.binding)
        }
        if (response.code() == 401) {
            expireIfCurrent(host, endpoint)
            throw UnauthorizedSessionException()
        }
        if (!response.isSuccessful || registry.snapshot() !== endpoint || !isCurrentDelivery(context)) {
            return@runSuspendCatching HeldExecutionState.Unknown
        }
        val reply = response.body()
        fun field(name: String) = (reply?.get(name) as? JsonPrimitive)?.takeIf { it.isString }?.content
        when (field("status")) {
            "accepted" -> HeldExecutionState.Accepted
            "reserved" -> HeldExecutionState.Waiting
            "resumable" -> field("resumeToken")?.takeIf { resumeToken == null && it.isNotBlank() }
                ?.let { HeldExecutionState.Resumable(it) } ?: HeldExecutionState.Unknown
            else -> HeldExecutionState.Unknown
        }
    }

    override suspend fun openThread(roomId: String): Result<RoomThreadSnapshot> = runSuspendCatching {
        val (host, endpoint) = endpoint()
        val response = api.getRoom(roomId, endpoint.binding)
        if (registry.snapshot() !== endpoint || hostRepository.activeProfile.value?.id != host.id) throw HostNotConnectedException()
        if (response.code() == 401) {
            expireIfCurrent(host, endpoint)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            val message = err?.message?.takeIf { it.isNotBlank() }
                ?: "그룹 대화를 불러오지 못했습니다 (HTTP ${response.code()})"
            if (response.code() == 403 || isForbiddenScopeCode(err?.code)) {
                throw AccessForbiddenException(
                    httpStatus = response.code(),
                    errorCode = err?.code,
                    message = message,
                )
            }
            throw IllegalStateException(message)
        }
        val room = DeskMappers.decodeRoomPayload(body)
        require(room.roomId == roomId) { "다른 방의 응답입니다" }
        kotlin.coroutines.coroutineContext[RoomDetailObserver]?.receive?.invoke(room)
        val scope = ((body["roomSendScope"] ?: (body["room"] as? JsonObject)?.get("roomSendScope")) as? JsonPrimitive)
            ?.content?.takeIf { it.length == 64 && !endpoint.bearerToken.isNullOrBlank() }
        val key = scope?.let { RoomDeliveryKey(host, endpoint, roomId, it) }
        val pending = key?.let { outbox.pending(it) }
        if (registry.snapshot() !== endpoint || hostRepository.activeProfile.value?.id != host.id) throw HostNotConnectedException()
        val detail = body["room"] as? JsonObject ?: body
        val progress = detail.progressFor(room.activeChainId)?.let { expected ->
            val pinned = runSuspendCatching {
                api.getRoomReplyProgress(roomId, expected.chainId, endpoint.binding)
            }.getOrNull()
            if (pinned?.code() == 401) {
                expireIfCurrent(host, endpoint)
                throw UnauthorizedSessionException()
            }
            pinned?.takeIf { it.isSuccessful }?.body()?.takeIf {
                it["chainId"] == JsonPrimitive(expected.chainId)
            }?.progressFor(expected.chainId)
        }
        if (registry.snapshot() !== endpoint || hostRepository.activeProfile.value?.id != host.id) throw HostNotConnectedException()
        RoomThreadSnapshot(room.copy(replyProgress = progress), key?.context, pending)
    }

    override suspend fun listRoomMessagesPage(
        roomId: String,
        beforeSeq: String?,
        limit: Int,
    ): Result<RoomMessagesPage> = runSuspendCatching {
        val (active, snap) = requireConnectedSession()
        val response = api.getRoomMessagesPage(
            roomId = roomId,
            limit = limit.coerceIn(1, 100),
            beforeSeq = beforeSeq?.trim()?.takeIf { it.isNotEmpty() },
        )
        if (response.code() == 401) {
            expireIfCurrent(active, snap)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            val message = mapRoomError(response.code(), err?.code, err?.message, "이전 메시지를 불러오지 못했습니다")
            if (response.code() == 403 || isForbiddenScopeCode(err?.code)) {
                throw AccessForbiddenException(
                    httpStatus = response.code(),
                    errorCode = err?.code,
                    message = message,
                )
            }
            throw IllegalStateException(message)
        }
        DeskMappers.mapRoomMessagesPage(body, roomId)
    }

    override suspend fun createRoom(
        name: String,
        botIds: List<String>,
        mode: String,
        maxHops: Int?,
        coordinatorBotId: String?,
        starterPrompt: String?,
    ): Result<RoomSummary> = runSuspendCatching {
        val (active, snap) = requireMutableSession()
        val cleanMembers = botIds.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        require(cleanMembers.size >= 2) { "그룹 대화는 2명 이상의 봇을 선택해야 합니다" }
        val cleanName = name.trim().ifBlank { "새 그룹 대화" }
        val cleanMode = mode.trim().ifBlank { "coordinator" }
        val response = api.createRoom(
            CreateRoomRequestDto(
                name = cleanName,
                mode = cleanMode,
                botIds = cleanMembers,
                memberBotIds = cleanMembers,
                members = cleanMembers,
                maxHops = maxHops,
                coordinatorBotId = coordinatorBotId?.trim()?.takeIf { it.isNotEmpty() },
                starterPrompt = starterPrompt?.trim()?.takeIf { it.isNotEmpty() },
            ),
        )
        if (response.code() == 401) {
            expireIfCurrent(active, snap)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 대화를 만들지 못했습니다"),
            )
        }
        snapshotCoordinator.invalidateForMutation()
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun updateRoom(
        roomId: String,
        name: String?,
        botIds: List<String>?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?,
        turnSeq: Int,
    ): Result<RoomSummary> = runSuspendCatching {
        val (active, snap) = requireMutableSession()
        val cleanMembers = botIds?.map { it.trim() }?.filter { it.isNotEmpty() }?.distinct()
        if (cleanMembers != null) {
            require(cleanMembers.size >= 2) { "그룹 대화는 2명 이상의 봇이 필요합니다" }
        }
        val response = api.updateRoom(
            roomId = roomId,
            request = PatchRoomRequestDto(
                name = name?.trim()?.takeIf { it.isNotEmpty() },
                botIds = cleanMembers,
                memberBotIds = cleanMembers,
                members = cleanMembers,
                mode = mode?.trim()?.takeIf { it.isNotEmpty() },
                maxHops = maxHops,
                coordinatorBotId = coordinatorBotId?.trim()?.takeIf { it.isNotEmpty() },
                turnSeq = turnSeq,
            ),
        )
        if (response.code() == 401) {
            expireIfCurrent(active, snap)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            if (err?.code == "turn_seq_conflict") throw RoomEditConflict()
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 대화 설정을 변경하지 못했습니다"),
            )
        }
        snapshotCoordinator.invalidateForMutation()
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun submit(context: RoomDeliveryContext, submission: RoomSubmission): Result<RoomSendResult> = runSuspendCatching {
        requireMutableScope()
        val (content, turnSeq, attachments, sendMode, resume, deepDrill, replyTarget) = submission
        val cleanContent = content.trim()
        require(cleanContent.isNotEmpty() || attachments.isNotEmpty() || resume) { "보낼 메시지를 입력하세요" }
        val uploadAttachments = attachments
            .takeIf { it.isNotEmpty() }
            ?.map {
                com.agentflow.mobile.core.network.dto.ChatAttachmentUploadDto(
                    name = it.name,
                    mimeType = it.mimeType,
                    dataBase64 = it.dataBase64,
                )
            }
        val request = SendRoomMessageRequestDto(
            clientMessageId = UUID.randomUUID().toString(),
            roomSendScope = context.scope,
            content = cleanContent,
            turnSeq = turnSeq,
            attachments = uploadAttachments,
            sendMode = sendMode?.wire,
            resume = if (resume) true else null,
            deepDrill = deepDrill,
            replyTarget = toReplyTargetDto(replyTarget),
        )
        val caller = kotlin.coroutines.coroutineContext
        val observer = caller[RoomDetailObserver]
        outbox.deliver(key(context), request, null) { body ->
            val result = post(context, body)
            val room = result.room
            if (room != null && observer != null) {
                withContext(NonCancellable) {
                    withContext(caller.minusKey(Job)) {
                        if (isCurrentDelivery(context)) observer.receive(room)
                    }
                }
            }
            result
        }
    }

    override suspend fun retry(context: RoomDeliveryContext, pending: PendingRoomDelivery) = runSuspendCatching {
        requireMutableScope()
        val deliveryState = checkHeldExecution(context, pending.id, resumeToken = null)
            .getOrElse { error ->
                if (error is UnauthorizedSessionException) throw RoomDeliveryDeferred(pending, error)
                val msg = "전송 상태를 확인하지 못했습니다. 중복 전송을 막기 위해 잠시 후 상태를 다시 확인해 주세요."
                throw RoomDeliveryDeferred(pending, IllegalStateException(msg, error), message = msg)
            }
        when (deliveryState) {
            HeldExecutionState.Accepted -> {
                outbox.discard(key(context), pending)
                RoomSendResult(room = openThread(context.roomId).getOrNull()?.room)
            }
            HeldExecutionState.Waiting -> {
                val msg = "메시지 실행 예약 상태를 확인 중입니다. 중복 전송을 막기 위해 잠시 후 다시 확인해 주세요."
                throw RoomDeliveryDeferred(pending, IllegalStateException(msg), message = msg)
            }
            is HeldExecutionState.Resumable -> {
                val msg = "미실행 상태가 확인되었습니다. 실행을 이어가려면 다시 실행을 눌러 확인해 주세요."
                throw RoomDeliveryDeferred(
                    pending = pending,
                    cause = IllegalStateException(msg),
                    resumableToken = deliveryState.token,
                    message = msg,
                )
            }
            is HeldExecutionState.Checking, HeldExecutionState.Unknown -> {
                val msg = "전송 실행 여부를 아직 확인할 수 없습니다. 중복 전송을 막기 위해 상태를 다시 확인해 주세요."
                throw RoomDeliveryDeferred(pending, IllegalStateException(msg), message = msg)
            }
        }
    }

    override suspend fun resumePendingDelivery(
        context: RoomDeliveryContext,
        pending: PendingRoomDelivery,
        resumeToken: String,
    ): Result<RoomSendResult> = runSuspendCatching {
        requireMutableScope()
        val cleanToken = resumeToken.trim()
        require(cleanToken.isNotEmpty()) { "재개 토큰이 비어 있습니다. 상태를 다시 확인해 주세요." }
        val resumed = checkHeldExecution(context, pending.id, resumeToken = cleanToken)
            .getOrElse { error ->
                if (error is UnauthorizedSessionException) throw RoomDeliveryDeferred(pending, error)
                val msg = "재개 요청을 완료하지 못했습니다. 상태를 다시 확인해 주세요."
                throw RoomDeliveryDeferred(pending, IllegalStateException(msg, error), message = msg)
            }
        when (resumed) {
            HeldExecutionState.Accepted -> {
                outbox.discard(key(context), pending)
                RoomSendResult(room = openThread(context.roomId).getOrNull()?.room)
            }
            else -> {
                val msg = "재개 요청을 완료하지 못했습니다. 상태를 다시 확인해 주세요."
                throw RoomDeliveryDeferred(pending, IllegalStateException(msg), message = msg)
            }
        }
    }

    override suspend fun discard(context: RoomDeliveryContext, pending: PendingRoomDelivery) = runSuspendCatching {
        outbox.discard(key(context), pending)
    }

    private suspend fun post(context: RoomDeliveryContext, request: SendRoomMessageRequestDto): RoomSendResult {
        val (host, endpoint) = endpoint()
        if (!MobileScope.isMobileOwner(host.scope) ||
            RoomDeliveryKey(host, endpoint, context.roomId, context.scope).context != context
        ) throw RoomPostRefused("연결 또는 전송 권한이 변경되었습니다")
        val response = api.sendRoomMessage(context.roomId, request, endpoint.binding)
        if (response.code() == 401) {
            expireIfCurrent(host, endpoint)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            val code = response.code()
            val errCode = err?.code
            if (code == 409 && (errCode == "room_queue_launch_uncertain" || errCode == "room_queue_launch_reserved")) {
                val message = if (errCode == "room_queue_launch_uncertain") {
                    "실행 여부를 확인하지 못했습니다. 중복 전송을 막기 위해 상태를 확인한 뒤 다시 시도해 주세요."
                } else {
                    "이미 실행 예약이 잡혀 있습니다. 잠시 후 상태를 다시 확인해 주세요."
                }
                throw IllegalStateException(message)
            }
            if (code in 400..499 && code != 408 && code != 425 && code != 429 && errCode != null) {
                val message = when {
                    errCode == "room_message_id_conflict" -> "같은 전송 번호로 다른 내용이 등록됐습니다"
                    errCode == "turn_seq_conflict" -> "대화 순서가 바뀌어 전송이 거절됐습니다"
                    code == 403 -> "이 대화에 메시지를 보낼 권한이 없습니다"
                    code == 404 -> "대화방을 찾을 수 없습니다"
                    else -> mapRoomError(code, errCode, null, "서버에서 전송을 거절했습니다 (HTTP $code)")
                }
                throw RoomPostRefused(message)
            }
            throw IllegalStateException("그룹 메시지의 수락 여부를 확인할 수 없습니다 (HTTP $code)")
        }
        return DeskMappers.decodeRoomSendResult(body, context.roomId).also {
            require(it.room == null || it.room?.roomId == context.roomId) { "다른 방의 응답입니다" }
        }
    }

    override suspend fun stopRoom(
        roomId: String,
        reason: String?,
    ): Result<RoomSummary> = stopRoom(roomId, reason, null)

    override suspend fun stopRoom(
        roomId: String,
        reason: String?,
        botId: String?,
    ): Result<RoomSummary> = runSuspendCatching {
        val (active, snap) = requireMutableSession()
        val cleanReason = reason?.trim()?.takeIf { it.isNotEmpty() }
        val cleanBotId = botId?.trim()?.takeIf { it.isNotEmpty() }
        val request = StopRoomRequestDto(reason = cleanReason, botId = cleanBotId)
        val response = if (cleanBotId != null) {
            api.haltRoom(roomId = roomId, request = request)
        } else {
            api.stopRoom(roomId = roomId, request = request)
        }
        if (response.code() == 401) {
            expireIfCurrent(active, snap)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 대화를 멈추지 못했습니다"),
            )
        }
        snapshotCoordinator.invalidateForMutation()
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: Map<String, String>?,
    ): Result<RoomCardCommitResult> = runSuspendCatching {
        val (active, snap) = requireMutableSession()
        val cleanCardId = cardId.trim()
        require(cleanCardId.isNotEmpty()) { "처리할 카드 정보가 비어 있습니다." }
        val paramsObject = params
            ?.takeIf { it.isNotEmpty() }
            ?.let { entries ->
                JsonObject(entries.mapValues { (_, v) -> JsonPrimitive(v) })
            }
        val response = api.commitRoomCard(
            roomId = roomId,
            cardId = cleanCardId,
            request = CommitRoomCardRequestDto(
                actionKind = actionKind.wire,
                optionId = optionId?.trim()?.takeIf { it.isNotEmpty() },
                params = paramsObject,
            ),
        )
        if (response.code() == 401) {
            expireIfCurrent(active, snap)
            throw UnauthorizedSessionException()
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            if (err?.code == "card_already_settled" || (response.code() == 409 && err?.code.isNullOrBlank())) {
                throw RoomCardRemoteSettledException(
                    cardId = cleanCardId,
                    settledStatus = RoomOwnerCardStatus.COMMITTED,
                    message = "이미 처리된 카드입니다.",
                )
            }
            if (err?.code == "card_expired" || response.code() == 410) {
                throw RoomCardRemoteSettledException(
                    cardId = cleanCardId,
                    settledStatus = RoomOwnerCardStatus.EXPIRED,
                    message = "만료된 카드입니다.",
                )
            }
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "카드 작업을 처리하지 못했습니다."),
            )
        }
        DeskMappers.decodeRoomCardCommitResult(body)
            ?: DeskMappers.decodeRoomCardCommitExecution(body).let { execution ->
                RoomCardCommitResult(
                    room = getRoom(roomId).getOrThrow(),
                    execution = execution,
                    delegated = execution?.delegated,
                    afRunId = execution?.afRunId,
                )
            }
    }

    override fun observeRealtimeEvents(): Flow<DeskRealtimeEvent> =
        realtimeRepository.observeEvents()

    private fun toReplyTargetDto(target: RoomReplyTarget?): RoomReplyTargetDto? = when (target) {
        null, RoomReplyTarget.Auto -> null
        RoomReplyTarget.All -> RoomReplyTargetDto(mode = "all")
        is RoomReplyTarget.Bot -> target.botId.trim().takeIf { it.isNotEmpty() }?.let {
            RoomReplyTargetDto(mode = "bot", botId = it)
        }
    }

    private fun requireConnectedSession(): Pair<com.agentflow.mobile.core.model.HostProfile, com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint?> {
        val active = requireConnectedHost()
        val snap = registry.snapshot()?.takeIf { it.baseUrl == active.baseUrl }
        return active to snap
    }

    private fun requireMutableSession(): Pair<com.agentflow.mobile.core.model.HostProfile, com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint?> {
        val active = requireMutableScope()
        val snap = registry.snapshot()?.takeIf { it.baseUrl == active.baseUrl }
        return active to snap
    }

    private fun expireIfCurrent(
        host: com.agentflow.mobile.core.model.HostProfile,
        snap: com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint?,
    ) {
        val current = hostRepository.activeProfile.value
        val matchesHost = current != null &&
            current.id == host.id &&
            current.baseUrl == host.baseUrl &&
            current.pairedAtEpochMs == host.pairedAtEpochMs
        val matchesSnap = snap == null || registry.snapshot() === snap
        if (matchesHost && matchesSnap) {
            snap?.let(registry::notifyUnauthorized)
            expiry.expire(host)
        }
    }

    private fun requireConnectedHost(): com.agentflow.mobile.core.model.HostProfile {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (expiry.isExpired(active)) throw UnauthorizedSessionException()
        return active
    }

    private fun requireMutableScope(): com.agentflow.mobile.core.model.HostProfile {
        val active = requireConnectedHost()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 보기만 권한에서는 변경할 수 없습니다 (mobile_readonly)")
        }
        return active
    }

    private fun mapRoomError(
        httpCode: Int,
        code: String?,
        serverMessage: String?,
        fallback: String,
    ): String = when {
        code == "mobile_scope_denied" || code == "mobile_readonly" || code == "mobile_forbidden" ->
            "보기 전용 권한에서는 실행할 수 없습니다."
        code == "E_ESTOP" || code == "estop_active" ->
            "전체 정지 중이라 실행할 수 없습니다."
        code == "turn_seq_conflict" ->
            "다른 기기에서 대화가 업데이트됐습니다. 다시 시도해 주세요."
        code == "card_already_settled" ->
            "이미 처리된 카드입니다."
        code == "card_expired" || httpCode == 410 ->
            "만료된 카드입니다."
        code == "card_not_found" ->
            "해당 카드를 찾을 수 없습니다."
        code == "bot_not_turn_owner" ->
            "현재 응답 중인 봇이 아니어서 멈출 수 없습니다."
        else -> serverMessage?.takeIf { it.isNotBlank() } ?: fallback
    }
}

internal fun JsonObject.progressFor(chain: String?): RoomReplyProgress? {
    val value = get("replyProgress") ?: return null
    return runCatching { Json.decodeFromJsonElement<RoomReplyProgress>(value) }.getOrNull()?.takeIf { it.matches(chain) }
}
