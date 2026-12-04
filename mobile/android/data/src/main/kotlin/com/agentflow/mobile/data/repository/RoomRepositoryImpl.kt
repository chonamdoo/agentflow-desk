package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardCommitResult
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomMessagesPage
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.RoomSendResult
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.CommitRoomCardRequestDto
import com.agentflow.mobile.core.network.dto.CreateRoomRequestDto
import com.agentflow.mobile.core.network.dto.PatchRoomRequestDto
import com.agentflow.mobile.core.network.dto.RoomReplyTargetDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.StopRoomRequestDto
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.RoomRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow

@Singleton
class DeskRealtimeRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val realtimeClient: DeskRealtimeClient,
) : DeskRealtimeRepository {

    override fun observeEvents(): Flow<DeskRealtimeEvent> = flow {
        val profile = hostRepository.activeProfile.value ?: return@flow
        val token = hostRepository.activeBearerToken()
        emitAll(realtimeClient.observeEvents(baseUrl = profile.baseUrl, bearerToken = token))
    }
}

@Singleton
class RoomRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val realtimeRepository: DeskRealtimeRepository,
) : RoomRepository {

    override suspend fun listRooms(): Result<List<RoomSummary>> = runCatching {
        requireConnectedHost()
        val response = api.getRooms()
        if (response.code() == 401) throw UnauthorizedSessionException()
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

    override suspend fun getRoom(roomId: String): Result<RoomSummary> = runCatching {
        requireConnectedHost()
        val response = api.getRoom(roomId)
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                err?.message?.takeIf { it.isNotBlank() }
                    ?: "그룹 대화를 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun listRoomMessagesPage(
        roomId: String,
        beforeSeq: String?,
        limit: Int,
    ): Result<RoomMessagesPage> = runCatching {
        requireConnectedHost()
        val response = api.getRoomMessagesPage(
            roomId = roomId,
            limit = limit.coerceIn(1, 100),
            beforeSeq = beforeSeq?.trim()?.takeIf { it.isNotEmpty() },
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "이전 메시지를 불러오지 못했습니다"),
            )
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
    ): Result<RoomSummary> = runCatching {
        requireMutableScope()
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
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 대화를 만들지 못했습니다"),
            )
        }
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun updateRoom(
        roomId: String,
        name: String?,
        botIds: List<String>?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?,
    ): Result<RoomSummary> = runCatching {
        requireMutableScope()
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
            ),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 대화 설정을 변경하지 못했습니다"),
            )
        }
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun sendMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
    ): Result<RoomSendResult> = sendMessage(roomId, content, turnSeq, emptyList(), null, false)

    override suspend fun sendMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<RoomSendResult> = sendMessage(roomId, content, turnSeq, attachments, null, false)

    override suspend fun sendMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        sendMode: RoomSendMode?,
        resume: Boolean,
    ): Result<RoomSendResult> = sendMessage(roomId, content, turnSeq, attachments, sendMode, resume, null)

    override suspend fun sendMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        sendMode: RoomSendMode?,
        resume: Boolean,
        deepDrill: Boolean?,
    ): Result<RoomSendResult> = sendMessage(roomId, content, turnSeq, attachments, sendMode, resume, deepDrill, null)

    override suspend fun sendMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        sendMode: RoomSendMode?,
        resume: Boolean,
        deepDrill: Boolean?,
        replyTarget: RoomReplyTarget?,
    ): Result<RoomSendResult> = runCatching {
        requireMutableScope()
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
        val replyTargetDto = toReplyTargetDto(replyTarget)
        val response = api.sendRoomMessage(
            roomId = roomId,
            request = SendRoomMessageRequestDto(
                content = cleanContent,
                turnSeq = turnSeq,
                attachments = uploadAttachments,
                sendMode = sendMode?.wire,
                resume = if (resume) true else null,
                deepDrill = deepDrill,
                replyTarget = replyTargetDto,
            ),
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 메시지를 보내지 못했습니다"),
            )
        }
        DeskMappers.decodeRoomSendResult(body, roomId)
    }

    override suspend fun stopRoom(
        roomId: String,
        reason: String?,
    ): Result<RoomSummary> = stopRoom(roomId, reason, null)

    override suspend fun stopRoom(
        roomId: String,
        reason: String?,
        botId: String?,
    ): Result<RoomSummary> = runCatching {
        requireMutableScope()
        val cleanReason = reason?.trim()?.takeIf { it.isNotEmpty() }
        val cleanBotId = botId?.trim()?.takeIf { it.isNotEmpty() }
        val request = StopRoomRequestDto(reason = cleanReason, botId = cleanBotId)
        val response = if (cleanBotId != null) {
            api.haltRoom(roomId = roomId, request = request)
        } else {
            api.stopRoom(roomId = roomId, request = request)
        }
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val err = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                mapRoomError(response.code(), err?.code, err?.message, "그룹 대화를 멈추지 못했습니다"),
            )
        }
        DeskMappers.decodeRoomPayload(body)
    }

    override suspend fun commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: Map<String, String>?,
    ): Result<RoomCardCommitResult> = runCatching {
        requireMutableScope()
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
        if (response.code() == 401) throw UnauthorizedSessionException()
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

    private fun requireConnectedHost() {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
    }

    private fun requireMutableScope() {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(active.scope)) {
            throw IllegalStateException("거부 — 보기만 권한에서는 변경할 수 없습니다 (mobile_readonly)")
        }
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
