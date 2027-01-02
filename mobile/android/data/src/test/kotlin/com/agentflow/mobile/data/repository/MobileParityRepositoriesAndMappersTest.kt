package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotExecutionMode
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotToolActivityKind
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.BotChatMessagesResponseDto
import com.agentflow.mobile.core.network.dto.BotChatSendRequestDto
import com.agentflow.mobile.core.network.dto.BotChatSendResponseDto
import com.agentflow.mobile.core.network.dto.BotDetailResponseDto
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.BotTemplateListingDto
import com.agentflow.mobile.core.network.dto.CreateRoomRequestDto
import com.agentflow.mobile.core.network.dto.DeleteBotResponseDto
import com.agentflow.mobile.core.network.dto.PatchRoomRequestDto
import com.agentflow.mobile.core.network.dto.RoomMessageDto
import com.agentflow.mobile.core.network.dto.RoomsResponseDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.StopRoomRequestDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.RoomDeliveryDeferred
import com.agentflow.mobile.domain.repository.RoomSubmission
import org.junit.Rule
import org.junit.rules.TemporaryFolder
import retrofit2.Response

class MobileParityRepositoriesAndMappersTest {
    @get:Rule val directory = TemporaryFolder()

    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun decodesVerbatimR1RoomDtoWithCanonicalAndLegacyKeysAndPreservesUnknownMode() {
        val rawRoomsJson = """
            {
              "rooms": [
                {
                  "roomId": "room-r1",
                  "name": "아키텍처 리뷰",
                  "mode": "custom_panel_v2",
                  "coordinatorBotId": "bot-lead",
                  "state": "COMPLETED",
                  "turnOwner": null,
                  "turnSeq": 4,
                  "hopCount": 3,
                  "hops": 3,
                  "maxHops": 6,
                  "standupNextIndex": 1,
                  "policyEpoch": 2,
                  "taint": 0,
                  "starterPrompt": "신규 모바일 계약을 점검해줘",
                  "haltReason": null,
                  "haltedReason": null,
                  "activeChainId": "chain-9",
                  "interruptRequested": false,
                  "inRoomHandoff": true,
                  "members": ["bot-lead", "bot-ui"],
                  "memberDetails": [
                    { "botId": "bot-lead", "ordinal": 0, "displayName": "설계 봇", "provider": "claude", "model": "claude-sonnet-4" },
                    { "botId": "bot-ui", "ordinal": 1, "displayName": "UI 봇", "provider": "codex", "model": "gpt-5.1" }
                  ],
                  "messages": [
                    {
                      "messageId": "m-u1",
                      "msgId": "m-u1",
                      "roomId": "room-r1",
                      "senderRole": "user",
                      "originClass": "owner",
                      "senderBotId": null,
                      "authorRef": "owner",
                      "content": "@bot-ui 레이아웃을 검토해줘",
                      "bodyText": "@bot-ui 레이아웃을 검토해줘",
                      "hop": 0,
                      "turnSeq": 1,
                      "seqOrder": 1,
                      "status": "done",
                      "createdAt": 1732900001000
                    },
                    {
                      "messageId": "m-b1",
                      "msgId": "m-b1",
                      "roomId": "room-r1",
                      "senderRole": "assistant",
                      "originClass": "bot",
                      "senderBotId": "bot-ui",
                      "authorRef": "bot-ui",
                      "content": "모바일 카드 여백을 점검했습니다.",
                      "bodyText": "모바일 카드 여백을 점검했습니다.",
                      "hop": 1,
                      "turnSeq": 2,
                      "seqOrder": 2,
                      "provider": "codex",
                      "model": "gpt-5.1",
                      "status": "done",
                      "createdAt": 1732900005000
                    }
                  ]
                }
              ]
            }
        """.trimIndent()

        val decoded = json.decodeFromString(RoomsResponseDto.serializer(), rawRoomsJson)
        val room = DeskMappers.mapRoom(decoded.rooms.single())

        assertEquals("room-r1", room.roomId)
        assertEquals("custom_panel_v2", room.mode)
        assertEquals("custom_panel_v2", room.modeLabelKo)
        assertTrue(room.isCompleted)
        assertTrue(room.canSendMessage)
        assertEquals(3, room.hopCount)
        assertEquals("신규 모바일 계약을 점검해줘", room.starterPrompt)
        assertEquals(listOf("bot-lead", "bot-ui"), room.members)
        assertEquals("claude · claude-sonnet-4", room.memberDetails[0].providerModelBadge)
        assertEquals(2, room.messages.size)
        assertTrue(room.messages[0].isUser)
        assertNull(room.messages[0].senderBotId)
        assertEquals("bot-ui", room.messages[1].senderBotId)
        assertEquals("codex · gpt-5.1", room.messages[1].providerModelBadge)
    }

    @Test
    fun roomRepositorySupportsCreateGetUpdateSendFollowUpAndStop() = runTest {
        var createdReq: CreateRoomRequestDto? = null
        var patchedReq: PatchRoomRequestDto? = null
        var sentReq: SendRoomMessageRequestDto? = null
        var stopCalled = false

        val api = object : StubApiService() {
            override suspend fun createRoom(request: CreateRoomRequestDto): Response<JsonObject> {
                createdReq = request
                val body = json.parseToJsonElement(
                    """
                    {
                      "roomId": "room-new",
                      "name": "${request.name}",
                      "mode": "${request.mode}",
                      "state": "IDLE",
                      "members": ["bot-a", "bot-b"],
                      "maxHops": 4
                    }
                    """.trimIndent(),
                ).jsonObject
                return Response.success(body)
            }

            override suspend fun getRoom(roomId: String, binding: HostBinding): Response<JsonObject> {
                val body = json.parseToJsonElement(
                    """
                    {
                      "roomId": "$roomId",
                      "roomSendScope": "${"a".repeat(64)}",
                      "name": "리뷰 룸",
                      "mode": "coordinator",
                      "state": "COMPLETED",
                      "turnSeq": 3,
                      "hopCount": 2,
                      "hops": 2,
                      "maxHops": 4,
                      "members": ["bot-a", "bot-b"]
                    }
                    """.trimIndent(),
                ).jsonObject
                return Response.success(body)
            }

            override suspend fun updateRoom(roomId: String, request: PatchRoomRequestDto): Response<JsonObject> {
                patchedReq = request
                val body = json.parseToJsonElement(
                    """
                    {
                      "roomId": "$roomId",
                      "name": "${request.name ?: "리뷰 룸"}",
                      "mode": "${request.mode ?: "coordinator"}",
                      "state": "IDLE",
                      "members": ["bot-a", "bot-b", "bot-c"]
                    }
                    """.trimIndent(),
                ).jsonObject
                return Response.success(body)
            }

            override suspend fun sendRoomMessage(roomId: String, request: SendRoomMessageRequestDto, binding: HostBinding): Response<JsonObject> {
                sentReq = request
                val body = json.parseToJsonElement(
                    """
                    {
                      "room": {
                        "roomId": "$roomId",
                        "name": "리뷰 룸",
                        "mode": "coordinator",
                        "state": "TURN_ACTIVE",
                        "turnSeq": 4,
                        "members": ["bot-a", "bot-b"]
                      },
                      "message": {
                        "messageId": "rmsg-followup",
                        "roomId": "$roomId",
                        "senderRole": "user",
                        "senderBotId": null,
                        "content": "${request.content}",
                        "turnSeq": 4,
                        "status": "done",
                        "createdAt": 1732903000000
                      }
                    }
                    """.trimIndent(),
                ).jsonObject
                return Response.success(body)
            }

            override suspend fun stopRoom(roomId: String, request: StopRoomRequestDto): Response<JsonObject> {
                stopCalled = true
                val body = json.parseToJsonElement(
                    """
                    {
                      "roomId": "$roomId",
                      "name": "리뷰 룸",
                      "mode": "coordinator",
                      "state": "HALTED",
                      "haltReason": "owner_stopped",
                      "members": ["bot-a", "bot-b"]
                    }
                    """.trimIndent(),
                ).jsonObject
                return Response.success(body)
            }
        }
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val repo = directory.roomRepository(FakeHostRepository(), api, realtime)

        val tooFew = repo.createRoom(name = "혼자 방", botIds = listOf("bot-a"))
        assertTrue(tooFew.isFailure)

        val defaultCreated = repo.createRoom(name = "기본 모드 방", botIds = listOf("bot-a", "bot-b")).getOrThrow()
        assertEquals("coordinator", createdReq?.mode)
        assertEquals("room-new", defaultCreated.roomId)

        val created = repo.createRoom(name = "디자인 리뷰", botIds = listOf("bot-a", "bot-b"), mode = "pipeline").getOrThrow()
        assertEquals("room-new", created.roomId)
        assertEquals("pipeline", createdReq?.mode)
        assertEquals(listOf("bot-a", "bot-b"), createdReq?.botIds)

        val fetched = repo.getRoom("room-new").getOrThrow()
        assertTrue(fetched.isCompleted)
        assertTrue(fetched.canSendMessage)

        val updated = repo.updateRoom(
            "room-new",
            name = "확장 리뷰",
            botIds = listOf("bot-a", "bot-b", "bot-c"),
            turnSeq = fetched.turnSeq,
        ).getOrThrow()
        assertEquals(fetched.turnSeq, patchedReq?.turnSeq)
        assertEquals(3, updated.members.size)
        assertEquals("확장 리뷰", patchedReq?.name)

        val context = requireNotNull(repo.openThread("room-new").getOrThrow().context)
        val sent = repo.submit(context, RoomSubmission("@bot-b 후속 점검 부탁해", null)).getOrThrow()
        assertEquals("@bot-b 후속 점검 부탁해", sentReq?.content)
        assertEquals("rmsg-followup", sent.message?.messageId)
        assertTrue(sent.room?.isRunning == true)

        val stopped = repo.stopRoom("room-new", reason = "owner_stopped").getOrThrow()
        assertTrue(stopCalled)
        assertTrue(stopped.isHalted)
        assertEquals("owner_stopped", stopped.haltReason)
    }

    @Test
    fun deleteBotRepositoryCallsDeleteEndpointAndRejectsReadonlyScope() = runTest {
        var deletedId: String? = null
        val api = object : StubApiService() {
            override suspend fun deleteBot(botId: String): Response<DeleteBotResponseDto> {
                deletedId = botId
                return Response.success(DeleteBotResponseDto(ok = true))
            }
        }
        val ownerRepo = BotOperationsRepositoryImpl(FakeHostRepository(), api)
        val okRes = ownerRepo.deleteBot("bot-deep-1")
        assertTrue(okRes.isSuccess)
        assertEquals("bot-deep-1", deletedId)

        val readonlyHost = ReadonlyHostRepository()
        val readonlyRepo = BotOperationsRepositoryImpl(readonlyHost, api)
        val denied = readonlyRepo.deleteBot("bot-deep-1")
        assertTrue(denied.isFailure)
        assertTrue(denied.exceptionOrNull()?.message.orEmpty().contains("mobile_readonly"))

        val errorApi = object : StubApiService() {
            override suspend fun deleteBot(botId: String): Response<DeleteBotResponseDto> =
                Response.error(
                    404,
                    """{"error":{"code":"not_found","message":"봇을 찾을 수 없습니다"}}"""
                        .toResponseBody("application/json".toMediaType()),
                )
        }
        val notFound = BotOperationsRepositoryImpl(FakeHostRepository(), errorApi).deleteBot("missing")
        assertTrue(notFound.isFailure)
        assertTrue(notFound.exceptionOrNull()?.message.orEmpty().contains("찾을 수 없습니다"))
    }

    @Test
    fun mapsBotAndTemplateExecutionModeToTwoStageDeepExecutionBadge() = runTest {
        val deepDto = json.decodeFromString(
            BotDto.serializer(),
            """{"botId":"b-deep","slug":"deep-drill","displayName":"딥 드릴","executionMode":"rewrite_and_execute"}""",
        )
        val deepBot = DeskMappers.mapBot(deepDto)
        assertEquals(BotExecutionMode.REWRITE_AND_EXECUTE, deepBot.executionMode)
        assertTrue(deepBot.isTwoStageDeepExecution)
        assertEquals("2단계 심화 자동 실행", deepBot.executionMode.labelKo)

        val singleDto = json.decodeFromString(
            BotDto.serializer(),
            """{"botId":"b-std","slug":"helper","displayName":"일반 봇"}""",
        )
        val singleBot = DeskMappers.mapBot(singleDto)
        assertEquals(BotExecutionMode.SINGLE_PASS, singleBot.executionMode)
        assertFalse(singleBot.isTwoStageDeepExecution)

        val tplDto = json.decodeFromString(
            BotTemplateListingDto.serializer(),
            """{"templateId":"ui-design","titleKo":"UI 디자인","executionMode":"rewrite_and_execute"}""",
        )
        val mappedTpl = DeskMappers.mapBotTemplate(tplDto)
        assertEquals(BotExecutionMode.REWRITE_AND_EXECUTE, mappedTpl.executionMode)
        assertTrue(mappedTpl.isTwoStageDeepExecution)

        val api = object : StubApiService() {
            override suspend fun getBotDetail(botId: String): Response<BotDetailResponseDto> =
                Response.success(
                    BotDetailResponseDto(
                        bot = BotDto(botId = botId, displayName = "UI 디자인", executionMode = null),
                        executionMode = "rewrite_and_execute",
                    ),
                )
        }
        val detail = BotOperationsRepositoryImpl(FakeHostRepository(), api).loadBotDetail("b-ui").getOrThrow()
        assertEquals(BotExecutionMode.REWRITE_AND_EXECUTE, detail.bot.executionMode)
        assertTrue(detail.bot.isTwoStageDeepExecution)
    }

    @Test
    fun decodesAndNormalizesToolEventsAndLegacyToolCallsAcrossOneToOneAndRoomMessages() = runTest {
        val chatDto = json.decodeFromString(
            BotChatMessageDto.serializer(),
            """
            {
              "messageId": "chat-1",
              "conversationId": "conv-1",
              "botId": "bot-1",
              "seq": 2,
              "role": "assistant",
              "content": "처리했습니다.",
              "toolEvents": [
                null,
                { "kind": "skill", "name": "qa-summary", "detail": "req-42" },
                { "kind": "skill", "name": "qa-summary", "detail": "req-42" },
                { "kind": "bot", "name": "@review-bot", "detail": "코드 검토" },
                { "kind": "collaboration", "name": "review-bot", "detail": "코드 검토" },
                { "tool": "bot_call", "name": "bot_call", "summary": "{\"kind\":\"outgoing\",\"mode\":\"ask\",\"peerBotName\":\"review-bot\"}" },
                { "tool": "bot_handoff_internal", "type": "bot_handoff" },
                { "kind": "tool", "name": "read_file", "detail": { "unexpected": true } }
              ]
            }
            """.trimIndent(),
        )
        val mappedChat = DeskMappers.mapBotChatMessage(chatDto)
        assertEquals(3, mappedChat.toolEvents.size)
        assertEquals(BotToolActivityKind.SKILL, mappedChat.toolEvents[0].kind)
        assertEquals("스킬 · qa-summary", mappedChat.toolEvents[0].badgeLabelKo)
        assertEquals(BotToolActivityKind.BOT, mappedChat.toolEvents[1].kind)
        assertEquals("협업 · @review-bot", mappedChat.toolEvents[1].badgeLabelKo)
        assertEquals(BotToolActivityKind.TOOL, mappedChat.toolEvents[2].kind)
        assertEquals("도구 · read_file", mappedChat.toolEvents[2].badgeLabelKo)

        val legacyRoomDto = json.decodeFromString(
            RoomMessageDto.serializer(),
            """
            {
              "messageId": "rmsg-legacy",
              "roomId": "room-1",
              "senderRole": "assistant",
              "senderBotId": "bot-2",
              "content": "명령 확인 완료",
              "toolEvents": null,
              "toolCalls": [
                { "tool": "command_execution", "actionClass": "exec", "summary": "git diff", "status": "done" },
                { "tool": "command_execution", "actionClass": "exec", "summary": "git diff", "status": "done" },
                { "tool": "bot_handoff", "summary": "{\"kind\":\"reply\",\"peerBotName\":\"bot-1\",\"replyPreview\":\"완료\"}" }
              ]
            }
            """.trimIndent(),
        )
        val mappedRoomMsg = DeskMappers.mapRoomMessage(legacyRoomDto)
        assertEquals(1, mappedRoomMsg.toolEvents.size)
        assertEquals(BotToolActivityKind.TOOL, mappedRoomMsg.toolEvents[0].kind)
        assertEquals("도구 · command_execution", mappedRoomMsg.toolEvents[0].badgeLabelKo)
        assertEquals("git diff", mappedRoomMsg.toolEvents[0].detail)

        val roomPayloadWithNullHop = json.parseToJsonElement(
            """
            {
              "room": {
                "roomId": "room-null-hop",
                "name": "딥 드릴",
                "mode": "pipeline",
                "state": "AWAITING_OWNER",
                "turnSeq": 2,
                "maxHops": 6,
                "members": ["b1", "b2"],
                "messages": [
                  {
                    "msgId": "rmsg-u1",
                    "roomId": "room-null-hop",
                    "originClass": "owner",
                    "bodyText": "새 아이템 고민중",
                    "hop": null,
                    "seqOrder": 0,
                    "status": null,
                    "turnSeq": 1,
                    "toolEvents": []
                  }
                ]
              }
            }
            """.trimIndent(),
        ).jsonObject
        val decodedRoom = DeskMappers.decodeRoomPayload(roomPayloadWithNullHop)
        assertEquals("awaiting_owner", decodedRoom.chainStatus)
        assertEquals(false, decodedRoom.isRunning)
        assertEquals(true, decodedRoom.isAwaitingOwner)
        assertEquals("확인 대기", decodedRoom.stateLabelKo)
        assertEquals(2, decodedRoom.effectiveHopCount)
        assertEquals(1, decodedRoom.messages.size)
        assertEquals(0, decodedRoom.messages[0].hop)
        assertEquals("done", decodedRoom.messages[0].status)
        assertEquals("새 아이템 고민중", decodedRoom.messages[0].content)

        val api = object : StubApiService() {
            override suspend fun getBotMessages(
                botId: String,
                conversationId: String?,
                afterSeq: Int?,
                limit: Int?,
            ): Response<BotChatMessagesResponseDto> = Response.success(
                BotChatMessagesResponseDto(
                    ok = true,
                    conversationId = "conv-1",
                    botId = botId,
                    messages = listOf(chatDto),
                ),
            )

            override suspend fun sendBotMessage(
                botId: String,
                request: BotChatSendRequestDto,
            ): Response<BotChatSendResponseDto> = Response.success(
                BotChatSendResponseDto(
                    ok = true,
                    conversationId = "conv-1",
                    assistantMessage = chatDto,
                ),
            )
        }
        val chatRepo = BotChatRepositoryImpl(FakeHostRepository(), api)
        val thread = chatRepo.loadMessages("bot-1", "conv-1").getOrThrow()
        assertEquals(3, thread.messages.single().toolEvents.size)
        val sent = chatRepo.sendMessage("bot-1", "요약해줘", "conv-1").getOrThrow()
        assertEquals(3, sent.assistantMessage?.toolEvents?.size)
    }

    @Test
    fun mapsBotChatMessagePhaseAndIsFinalWithUnknownFallback() {
        val pending = DeskMappers.mapBotChatMessage(
            BotChatMessageDto(messageId = "m1", conversationId = "c1", phase = "pending", isFinal = false),
        )
        assertEquals(BotMessagePhase.PENDING, pending.phase)
        assertEquals(false, pending.isFinal)
        assertFalse(pending.isFinalPhase)

        val pass2 = DeskMappers.mapBotChatMessage(
            BotChatMessageDto(messageId = "m2", conversationId = "c1", contentRevision = 3L, phase = "pass2", isFinal = false),
        )
        assertEquals(BotMessagePhase.PASS2, pass2.phase)
        assertFalse(pass2.isFinalPhase)

        val done = DeskMappers.mapBotChatMessage(
            BotChatMessageDto(messageId = "m3", conversationId = "c1", content = "작업 실행 중…", phase = "done", isFinal = true),
        )
        assertEquals(BotMessagePhase.DONE, done.phase)
        assertEquals(true, done.isFinal)
        assertTrue(done.isFinalPhase)

        val failed = DeskMappers.mapBotChatMessage(
            BotChatMessageDto(messageId = "m4", conversationId = "c1", phase = "failed", isFinal = true),
        )
        assertEquals(BotMessagePhase.FAILED, failed.phase)
        assertTrue(failed.isFinalPhase)

        val missing = DeskMappers.mapBotChatMessage(
            BotChatMessageDto(messageId = "m5", conversationId = "c1", phase = null, isFinal = null),
        )
        assertEquals(BotMessagePhase.UNKNOWN, missing.phase)
        assertEquals(null, missing.isFinal)
        assertFalse(missing.isFinalPhase)

        val unknown = DeskMappers.mapBotChatMessage(
            BotChatMessageDto(messageId = "m6", conversationId = "c1", phase = "unrecognized_phase", isFinal = true),
        )
        assertEquals(BotMessagePhase.UNKNOWN, unknown.phase)
        assertEquals(true, unknown.isFinal)
        assertFalse(unknown.isFinalPhase)
    }

    @Test
    fun roomRetryChecksDeliveryStatusNeverAutoResendsOnUnknownFailureOrResumableAndSeparatesExplicitResume() = runTest {
        var sendAttempts = 0
        var deliveryStatusChecks = 0
        var resumeAttempts = 0
        var lastResumeToken: String? = null
        var patchedTurnSeq: Int? = null
        val scope = "a".repeat(64)
        var deliveryStatusReply = "unknown"
        var deliveryStatusResumeToken: String? = null
        var deliveryStatusFailure: Throwable? = null
        var resumeDeliveryReply = "accepted"
        val api = object : StubApiService() {
            override suspend fun getRoom(roomId: String, binding: HostBinding): Response<JsonObject> =
                Response.success(
                    json.parseToJsonElement(
                        """{"room":{"roomId":"$roomId","name":"R","mode":"coordinator","state":"IDLE","turnSeq":7,"members":["b1","b2"],"roomSendScope":"$scope"}}""",
                    ).jsonObject,
                )

            override suspend fun updateRoom(roomId: String, request: PatchRoomRequestDto): Response<JsonObject> {
                patchedTurnSeq = request.turnSeq
                return Response.success(
                    json.parseToJsonElement(
                        """{"roomId":"$roomId","name":"R","mode":"coordinator","state":"IDLE","turnSeq":8,"members":["b1","b2"]}""",
                    ).jsonObject,
                )
            }

            override suspend fun sendRoomMessage(
                roomId: String,
                request: SendRoomMessageRequestDto,
                binding: HostBinding,
            ): Response<JsonObject> {
                sendAttempts += 1
                return Response.error(
                    409,
                    """{"error":{"code":"room_queue_launch_uncertain","message":"uncertain"}}"""
                        .toResponseBody("application/json".toMediaType()),
                )
            }

            override suspend fun roomDeliveryStatus(
                roomId: String,
                request: Map<String, String>,
                binding: HostBinding,
            ): Response<JsonObject> {
                deliveryStatusChecks += 1
                deliveryStatusFailure?.let { throw it }
                val tokenPart = deliveryStatusResumeToken?.let { ""","resumeToken":"$it"""" }.orEmpty()
                return Response.success(
                    json.parseToJsonElement("""{"status":"$deliveryStatusReply"$tokenPart}""").jsonObject,
                )
            }

            override suspend fun resumeRoomDelivery(
                roomId: String,
                request: Map<String, String>,
                binding: HostBinding,
            ): Response<JsonObject> {
                resumeAttempts += 1
                lastResumeToken = request["resumeToken"]
                return Response.success(
                    json.parseToJsonElement("""{"status":"$resumeDeliveryReply"}""").jsonObject,
                )
            }
        }
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val repo = directory.roomRepository(FakeHostRepository(), api, realtime)
        repo.updateRoom(roomId = "room-1", name = "Renamed", turnSeq = 7).getOrThrow()
        assertEquals(7, patchedTurnSeq)

        val thread = repo.openThread("room-1").getOrThrow()
        val ctx = requireNotNull(thread.context)
        val firstErr = repo.submit(ctx, RoomSubmission(content = "안녕", turnSeq = 7)).exceptionOrNull()
        assertTrue(firstErr is RoomDeliveryDeferred)
        val pending = (firstErr as RoomDeliveryDeferred).pending
        assertTrue(pending.canRetry)
        assertNull(pending.refusal)
        assertEquals(1, sendAttempts)

        deliveryStatusReply = "unknown"
        val unknownErr = repo.retry(ctx, pending).exceptionOrNull() as RoomDeliveryDeferred
        assertNull(unknownErr.resumableToken)
        assertEquals(1, sendAttempts)
        assertEquals(0, resumeAttempts)
        assertEquals(pending, repo.openThread("room-1").getOrThrow().pending)

        deliveryStatusFailure = java.io.IOException("timeout")
        val lookupErr = repo.retry(ctx, pending).exceptionOrNull() as RoomDeliveryDeferred
        assertNull(lookupErr.resumableToken)
        assertEquals(1, sendAttempts)
        assertEquals(0, resumeAttempts)
        deliveryStatusFailure = null

        deliveryStatusReply = "reserved"
        val waitingErr = repo.retry(ctx, pending).exceptionOrNull() as RoomDeliveryDeferred
        assertNull(waitingErr.resumableToken)
        assertEquals(1, sendAttempts)
        assertEquals(0, resumeAttempts)

        deliveryStatusReply = "resumable"
        deliveryStatusResumeToken = "tok-sig-123"
        val resumableErr = repo.retry(ctx, pending).exceptionOrNull() as RoomDeliveryDeferred
        assertEquals("tok-sig-123", resumableErr.resumableToken)
        assertEquals(1, sendAttempts)
        assertEquals(0, resumeAttempts)

        resumeDeliveryReply = "unknown"
        val failedResume = repo.resumePendingDelivery(ctx, pending, "tok-sig-123").exceptionOrNull() as RoomDeliveryDeferred
        assertNull(failedResume.resumableToken)
        assertEquals(1, resumeAttempts)
        assertEquals("tok-sig-123", lastResumeToken)
        assertEquals(pending, repo.openThread("room-1").getOrThrow().pending)

        resumeDeliveryReply = "accepted"
        val resumed = repo.resumePendingDelivery(ctx, pending, "tok-sig-123").getOrThrow()
        assertEquals(2, resumeAttempts)
        assertEquals(1, sendAttempts)
        assertEquals("room-1", resumed.room?.roomId)
        assertNull(repo.openThread("room-1").getOrThrow().pending)

        val secondPending = (repo.submit(ctx, RoomSubmission(content = "둘째", turnSeq = 7)).exceptionOrNull() as RoomDeliveryDeferred).pending
        assertEquals(2, sendAttempts)
        deliveryStatusReply = "accepted"
        deliveryStatusResumeToken = null
        val accepted = repo.retry(ctx, secondPending).getOrThrow()
        assertEquals(5, deliveryStatusChecks)
        assertEquals(2, sendAttempts)
        assertEquals("room-1", accepted.room?.roomId)
        assertNull(repo.openThread("room-1").getOrThrow().pending)
    }

    private class ReadonlyHostRepository : com.agentflow.mobile.domain.repository.HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-ro",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = "mobile:readonly",
            isActive = true,
        )
        override val profiles = MutableStateFlow(listOf(profile))
        override val activeProfile = MutableStateFlow<HostProfile?>(profile)
        override val vpnState = MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) =
            Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) =
            com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
    }
}
