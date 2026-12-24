package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.CreateRoomRequestDto
import com.agentflow.mobile.core.network.dto.DeleteBotResponseDto
import com.agentflow.mobile.core.network.dto.PatchRoomRequestDto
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
import org.junit.Assert.assertTrue
import org.junit.Test
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.RoomSubmission
import org.junit.Rule
import org.junit.rules.TemporaryFolder
import retrofit2.Response

class MobileParityRepositoriesAndMappersTest {
    @get:Rule val directory = TemporaryFolder()

    private val json = Json { ignoreUnknownKeys = true }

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

        val updated = repo.updateRoom("room-new", name = "확장 리뷰", botIds = listOf("bot-a", "bot-b", "bot-c")).getOrThrow()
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
