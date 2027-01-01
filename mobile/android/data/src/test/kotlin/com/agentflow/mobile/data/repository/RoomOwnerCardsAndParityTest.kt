package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.RoomCardActionKind
import com.agentflow.mobile.core.model.RoomCardEvidenceState
import com.agentflow.mobile.core.model.RoomCardRemoteSettledException
import com.agentflow.mobile.core.model.RoomOwnerCardKind
import com.agentflow.mobile.core.model.RoomOwnerCardStatus
import com.agentflow.mobile.core.model.RoomReplyTarget
import com.agentflow.mobile.core.model.RoomSendMode
import com.agentflow.mobile.core.model.TriangulationIndependence
import com.agentflow.mobile.core.model.TriangulationOutcome
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.CommitRoomCardRequestDto
import com.agentflow.mobile.core.network.dto.RoomMessagesPageResponseDto
import com.agentflow.mobile.core.network.dto.SendRoomMessageRequestDto
import com.agentflow.mobile.core.network.dto.StopRoomRequestDto
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.RoomDetailObserver
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.RoomSubmission
import org.junit.Rule
import org.junit.rules.TemporaryFolder
import retrofit2.Response

class RoomOwnerCardsAndParityTest {
    @get:Rule val directory = TemporaryFolder()

    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun replyProgressRequiresAnAuthorizedReadOfTheSameChain() = runTest {
        val evidence = """{"chainId":"c","complete":true,"pairs":[{"originMessageId":"q","recipientId":"b","executed":true,"handedOff":false,"replyMessageId":"a"}]}"""
        val requests = mutableListOf<Pair<String, String>>()
        var observedId: String? = null
        val api = object : StubApiService() {
            override suspend fun getRoom(roomId: String, binding: HostBinding): Response<JsonObject> {
                val base = """{"roomId":"$roomId","name":"readable","activeChainId":"c","replyProgress":$evidence}"""
                return Response.success(json.parseToJsonElement(base).jsonObject)
            }

            override suspend fun getRoomReplyProgress(roomId: String, chainId: String, binding: HostBinding): Response<JsonObject> {
                assertEquals(roomId, observedId)
                requests += roomId to chainId
                val body = when (roomId) {
                    "denied" -> return Response.error(404, "{}".toResponseBody("application/json".toMediaType()))
                    "other" -> """{"chainId":"other","replyProgress":$evidence}"""
                    "missing" -> """{"chainId":"c"}"""
                    else -> """{"chainId":"c","replyProgress":$evidence}"""
                }
                return Response.success(json.parseToJsonElement(body).jsonObject)
            }
        }
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val repo = directory.roomRepository(FakeHostRepository(), api, realtime)
        val ids = listOf("ok", "denied", "other", "missing")
        for (id in ids) {
            val room = kotlinx.coroutines.withContext(RoomDetailObserver { observedId = it.roomId }) {
                repo.openThread(id).getOrThrow().room
            }
            assertEquals("readable", room.name)
            assertEquals(if (id == "ok") "답장 완료 1/1" else null, room.replyProgress?.label)
        }
        assertEquals(ids.map { it to "c" }, requests)
    }

    @Test
    fun decodesOwnerCardsTokenBudgetAndBackwardCompatibleLegacyPayload() {
        val fullPayload = json.parseToJsonElement(
            """
            {
              "roomId": "room-1",
              "name": "기획 룸",
              "mode": "pipeline",
              "state": "HALTED_BUDGET",
              "activeChainStatus": "halted",
              "activeChainTokensUsed": 650,
              "activeChainTokenBudget": 500,
              "maxHops": 6,
              "members": ["bot-a", "bot-b"],
              "ownerCards": [
                {
                  "cardId": "card-prop-1",
                  "kind": "action_proposal",
                  "roomId": "room-1",
                  "chainId": "chain-1",
                  "reason": "리서치 완료",
                  "botId": "bot-a",
                  "prompt": "다음 작업을 선택하세요.",
                  "status": "pending",
                  "optionsJson": "[{\"optionId\":\"save-doc\",\"actionKind\":\"save_research_artifact\",\"label\":\"리서치 문서 저장\",\"params\":{\"title\":\"Q4 Market\"}}]",
                  "expiresAt": 1796300000000,
                  "committedAction": null,
                  "committedRef": null,
                  "createdAt": 1796213600000,
                  "seqOrder": 2
                },
                {
                  "cardId": "card-ask-1",
                  "kind": "ask_owner",
                  "roomId": "room-1",
                  "chainId": "chain-1",
                  "reason": "범위 확인",
                  "botId": "bot-b",
                  "prompt": "모바일 우선으로 진행할까요?",
                  "status": "committed",
                  "committedAction": "continue_with_bot",
                  "committedRef": "conv_9",
                  "createdAt": 1796213500000,
                  "seqOrder": 1
                }
              ],
              "messages": [
                {
                  "messageId": "m-pass",
                  "roomId": "room-1",
                  "senderRole": "assistant",
                  "senderBotId": "bot-b",
                  "content": "(pass)",
                  "status": "done"
                }
              ]
            }
            """.trimIndent(),
        ).jsonObject

        val room = DeskMappers.decodeRoomPayload(fullPayload)
        assertEquals(650L, room.activeChainTokensUsed)
        assertEquals(500L, room.activeChainTokenBudget)
        assertTrue(room.hasTokenBudget)
        assertTrue(room.isHaltedBudget)
        assertTrue(room.canResume)
        assertEquals("예산 중단", room.stateLabelKo)
        assertEquals(2, room.ownerCards.size)
        assertEquals("card-ask-1", room.ownerCards[0].cardId)
        assertEquals(RoomOwnerCardKind.ASK_OWNER, room.ownerCards[0].kind)
        assertEquals(RoomOwnerCardStatus.COMMITTED, room.ownerCards[0].status)
        assertEquals("conv_9", room.ownerCards[0].committedRef)
        assertEquals("card-prop-1", room.ownerCards[1].cardId)
        assertEquals(RoomOwnerCardKind.ACTION_PROPOSAL, room.ownerCards[1].kind)
        assertEquals(1, room.ownerCards[1].options.size)
        assertEquals("save-doc", room.ownerCards[1].options[0].optionId)
        assertEquals(RoomCardActionKind.SAVE_RESEARCH_ARTIFACT, room.ownerCards[1].options[0].actionKind)
        assertEquals("Q4 Market", room.ownerCards[1].options[0].params["title"])
        assertTrue(room.messages.first().isPassSignal)

        val legacyPayload = json.parseToJsonElement(
            """{"roomId":"room-old","name":"구형 룸","mode":"coordinator","state":"IDLE","maxHops":4,"members":["bot-a","bot-b"]}""",
        ).jsonObject
        val legacyRoom = DeskMappers.decodeRoomPayload(legacyPayload)
        assertEquals(0L, legacyRoom.activeChainTokensUsed)
        assertEquals(0L, legacyRoom.activeChainTokenBudget)
        assertTrue(legacyRoom.ownerCards.isEmpty())
    }

    @Test
    fun repositoryWiresSendModeResumePerBotHaltCommitAndBlocksReadonly() = runTest {
        val sentMessages = mutableListOf<SendRoomMessageRequestDto>()
        var haltedReq: StopRoomRequestDto? = null
        var committedReq: CommitRoomCardRequestDto? = null
        var commitCardId: String? = null

        val api = object : StubApiService() {
            override suspend fun getRoom(roomId: String, binding: HostBinding): Response<JsonObject> = Response.success(
                json.parseToJsonElement("""{"roomId":"$roomId","roomSendScope":"${"a".repeat(64)}"}""").jsonObject,
            )
            override suspend fun sendRoomMessage(
                roomId: String,
                request: SendRoomMessageRequestDto,
                binding: HostBinding,
            ): Response<JsonObject> {
                sentMessages += request
                val body = json.parseToJsonElement(
                    """{"roomId":"$roomId","name":"기획 룸","mode":"coordinator","state":"TURN_ACTIVE","members":["bot-a","bot-b"]}""",
                ).jsonObject
                return Response.success(body)
            }

            override suspend fun haltRoom(
                roomId: String,
                request: StopRoomRequestDto,
            ): Response<JsonObject> {
                haltedReq = request
                val body = json.parseToJsonElement(
                    """{"roomId":"$roomId","name":"기획 룸","mode":"coordinator","state":"HALTED","members":["bot-a","bot-b"]}""",
                ).jsonObject
                return Response.success(body)
            }

            override suspend fun commitRoomCard(
                roomId: String,
                cardId: String,
                request: CommitRoomCardRequestDto,
            ): Response<JsonObject> {
                commitCardId = cardId
                committedReq = request
                if (cardId == "card-expired") {
                    val errBody = """{"code":"card_expired","message":"expired"}"""
                        .toResponseBody("application/json".toMediaType())
                    return Response.error(410, errBody)
                }
                val body = json.parseToJsonElement(
                    """
                    {
                      "ok": true,
                      "provenance": "user",
                      "card": {
                        "cardId": "$cardId",
                        "kind": "action_proposal",
                        "roomId": "$roomId",
                        "chainId": "c1",
                        "reason": "done",
                        "status": "committed",
                        "committedAction": "${request.actionKind}",
                        "committedRef": "${if (request.actionKind == "continue_with_bot") "bot:bot-b" else "doc_7"}",
                        "createdAt": 1796213600000,
                        "seqOrder": 0
                      },
                      "execution": {
                        "actionKind": "${request.actionKind}",
                        "provenance": "user",
                        "targetSurface": "${if (request.actionKind == "continue_with_bot") "bot_chat" else "session_start"}",
                        "requiresHumanConfirmation": ${request.actionKind == "start_coding_new_branch"},
                        "artifactPath": "rooms/room-1/q4.md",
                        "prefill": {
                          "botId": "bot-b",
                          "displayName": "설계 봇",
                          "prompt": "그룹 토론 결과 이어가기",
                          "projectName": "agentflow-desk",
                          "branchName": "feat/room-next",
                          "task": "새 브랜치 작업 초안"
                        }
                      },
                      "room": {
                        "roomId": "$roomId",
                        "name": "기획 룸",
                        "mode": "coordinator",
                        "state": "COMPLETED",
                        "members": ["bot-a", "bot-b"],
                        "ownerCards": [
                          {
                            "cardId": "$cardId",
                            "kind": "action_proposal",
                            "roomId": "$roomId",
                            "chainId": "c1",
                            "reason": "done",
                            "status": "committed",
                            "committedAction": "${request.actionKind}",
                            "committedRef": "doc_7",
                            "createdAt": 1796213600000,
                            "seqOrder": 0
                          }
                        ]
                      }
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

        val delivery = requireNotNull(repo.openThread("room-1").getOrThrow().context)
        val caller = Thread.currentThread()
        var observed: Pair<String, Thread>? = null
        kotlinx.coroutines.withContext(RoomDetailObserver { observed = it.roomId to Thread.currentThread() }) {
            repo.submit(delivery, RoomSubmission("조향 지시", 2, sendMode = RoomSendMode.STEER)).getOrThrow()
        }
        assertEquals("room-1" to caller, observed)
        repo.submit(delivery, RoomSubmission("이어서 진행", null, resume = true)).getOrThrow()
        assertEquals("steer", sentMessages[0].sendMode)
        assertEquals("a".repeat(64), sentMessages[0].roomSendScope)
        assertTrue(sentMessages[0].clientMessageId != sentMessages[1].clientMessageId)
        assertEquals(null, sentMessages[0].resume)
        assertEquals(true, sentMessages[1].resume)
        val abandoned = launch {
            val owner = coroutineContext.job
            kotlinx.coroutines.withContext(RoomDetailObserver { owner.cancel() }) {
                repo.submit(delivery, RoomSubmission("성공 직후 닫기", 2)).getOrThrow()
            }
        }
        abandoned.join()
        assertTrue(abandoned.isCancelled)
        assertNull(repo.openThread("room-1").getOrThrow().pending)

        repo.stopRoom(roomId = "room-1", reason = "owner_stop", botId = "bot-a").getOrThrow()
        assertEquals("bot-a", haltedReq?.botId)

        val commitResult = repo.commitRoomCard(
            roomId = "room-1",
            cardId = "card-1",
            actionKind = RoomCardActionKind.SAVE_RESEARCH_ARTIFACT,
            optionId = "opt-save",
            params = mapOf("title" to "Q4"),
        ).getOrThrow()
        assertEquals("card-1", commitCardId)
        assertEquals("save_research_artifact", committedReq?.actionKind)
        assertEquals("opt-save", committedReq?.optionId)
        assertEquals("Q4", committedReq?.params?.get("title")?.jsonPrimitive?.content)
        assertEquals(RoomOwnerCardStatus.COMMITTED, commitResult.room.ownerCards.first().status)
        assertEquals("rooms/room-1/q4.md", commitResult.execution?.artifactPath)
        assertEquals("bot-b", commitResult.execution?.resolvedBotId())

        val codingResult = repo.commitRoomCard(
            roomId = "room-1",
            cardId = "card-2",
            actionKind = RoomCardActionKind.START_CODING_NEW_BRANCH,
            optionId = "opt-code",
        ).getOrThrow()
        assertEquals(true, codingResult.execution?.requiresHumanConfirmation)
        assertEquals("feat/room-next", codingResult.execution?.prefill?.branchName)
        assertEquals("새 브랜치 작업 초안", codingResult.execution?.prefill?.task)

        val expiredResult = repo.commitRoomCard(
            roomId = "room-1",
            cardId = "card-expired",
            actionKind = RoomCardActionKind.DISMISS,
        )
        assertTrue(expiredResult.isFailure)
        val settledErr = expiredResult.exceptionOrNull() as RoomCardRemoteSettledException
        assertEquals(RoomOwnerCardStatus.EXPIRED, settledErr.settledStatus)
        assertEquals("만료된 카드입니다.", settledErr.message)

        val readonlyHost = FakeHostRepository().apply {
            activeProfile.value = activeProfile.value!!.copy(scope = "mobile:readonly")
        }
        var networkTouched = false
        val guardedApi = object : StubApiService() {
            override suspend fun commitRoomCard(
                roomId: String,
                cardId: String,
                request: CommitRoomCardRequestDto,
            ): Response<JsonObject> {
                networkTouched = true
                return Response.success(JsonObject(emptyMap()))
            }
        }
        val readonlyRepo = directory.roomRepository(readonlyHost, guardedApi, realtime)
        val blocked = readonlyRepo.commitRoomCard(
            roomId = "room-1",
            cardId = "card-1",
            actionKind = RoomCardActionKind.START_CODING_NEW_BRANCH,
        )
        assertTrue(blocked.isFailure)
        assertFalse(networkTouched)
    }

    @Test
    fun realtimeParserDecodesHaltedBudgetEvent() {
        val raw = """{"type":"room.halted_budget","payload":{"roomId":"room-1","chainId":"c1","reason":"예산 초과"}}"""
        val event = DeskRealtimeEventParser.parseFrame(raw).single() as DeskRealtimeEvent.RoomHalted
        assertEquals("room-1", event.roomId)
        assertEquals("HALTED_BUDGET", event.state)
        assertEquals("예산 초과", event.reason)
    }

    @Test
    fun mapsWorkspaceDurationAfDelegationWriteModeAndSendsReplyTarget() = runTest {
        val roomPayload = json.parseToJsonElement(
            """
            {
              "roomId": "room-p2",
              "name": "Phase2 룸",
              "mode": "coordinator",
              "state": "IDLE",
              "workspacePath": "/Users/dev/agentflow/rooms/room-p2",
              "workspaceLabel": "room-p2",
              "members": ["bot-a", "bot-b"],
              "messages": [
                {
                  "messageId": "m-dur",
                  "roomId": "room-p2",
                  "senderRole": "assistant",
                  "senderBotId": "bot-a",
                  "content": "검토 끝났습니다.",
                  "durationMs": 3200
                }
              ]
            }
            """.trimIndent(),
        ).jsonObject
        val room = DeskMappers.decodeRoomPayload(roomPayload)
        assertEquals("/Users/dev/agentflow/rooms/room-p2", room.workspacePath)
        assertEquals("room-p2", room.workspaceLabel)
        assertEquals(3200L, room.messages.single().durationMs)
        assertEquals("3s 작업 완료", room.messages.single().durationBadgeKo)

        val delegatedCommitPayload = json.parseToJsonElement(
            """
            {
              "ok": true,
              "delegated": true,
              "afRunId": "af-run-777",
              "execution": {
                "actionKind": "start_coding_new_branch",
                "requiresHumanConfirmation": false,
                "delegated": true,
                "afRunId": "af-run-777",
                "prefill": {
                  "projectId": "proj-1",
                  "branchName": "feat/p2",
                  "task": "그룹 룸 구현"
                }
              },
              "room": {
                "roomId": "room-p2",
                "name": "Phase2 룸",
                "mode": "coordinator",
                "state": "COMPLETED",
                "members": ["bot-a", "bot-b"]
              }
            }
            """.trimIndent(),
        ).jsonObject
        val delegatedResult = DeskMappers.decodeRoomCardCommitResult(delegatedCommitPayload)!!
        assertEquals(true, delegatedResult.delegated)
        assertEquals("af-run-777", delegatedResult.afRunId)
        assertEquals(true, delegatedResult.execution?.isAfDelegated)
        assertTrue(delegatedResult.execution!!.settledFeedbackKo.contains("af-run-777"))

        val mappedBot = DeskMappers.mapBot(BotDto(botId = "bot-w", displayName = "빌더", writeMode = "workspace_write"))
        assertEquals("workspace_write", mappedBot.writeMode)
        val mappedDefaultBot = DeskMappers.mapBot(BotDto(botId = "bot-r", displayName = "리서처"))
        assertNull(mappedDefaultBot.writeMode)

        val sentRequests = mutableListOf<SendRoomMessageRequestDto>()
        val api = object : StubApiService() {
            override suspend fun getRoom(roomId: String, binding: HostBinding): Response<JsonObject> = Response.success(
                json.parseToJsonElement("""{"roomId":"$roomId","roomSendScope":"${"a".repeat(64)}"}""").jsonObject,
            )
            override suspend fun sendRoomMessage(
                roomId: String,
                request: SendRoomMessageRequestDto,
                binding: HostBinding,
            ): Response<JsonObject> {
                sentRequests += request
                val body = json.parseToJsonElement(
                    """{"roomId":"$roomId","name":"Phase2 룸","mode":"coordinator","state":"TURN_ACTIVE","members":["bot-a","bot-b"]}""",
                ).jsonObject
                return Response.success(body)
            }
        }
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val repo = directory.roomRepository(FakeHostRepository(), api, realtime)

        val delivery = requireNotNull(repo.openThread("room-p2").getOrThrow().context)
        val target = RoomReplyTarget.Bot(botId = "bot-a", botName = "설계 봇")
        repo.submit(delivery, RoomSubmission("특정 봇 호출", 1, replyTarget = target)).getOrThrow()
        repo.submit(delivery, RoomSubmission("전체 호출", 2, replyTarget = RoomReplyTarget.All)).getOrThrow()
        repo.submit(delivery, RoomSubmission("자동 호출", 3, replyTarget = RoomReplyTarget.Auto)).getOrThrow()
        assertEquals("bot", sentRequests[0].replyTarget?.mode)
        assertEquals("bot-a", sentRequests[0].replyTarget?.botId)
        assertEquals("all", sentRequests[1].replyTarget?.mode)
        assertNull(sentRequests[1].replyTarget?.botId)
        assertNull(sentRequests[2].replyTarget)
    }

    @Test
    fun repositoryListsRoomMessagesPageWithBeforeSeqAndMapsCursor() = runTest {
        val capturedQueries = mutableListOf<Pair<Int, String?>>()
        val api = object : StubApiService() {
            override suspend fun getRoomMessagesPage(
                roomId: String,
                limit: Int,
                beforeSeq: String?,
            ): Response<RoomMessagesPageResponseDto> {
                capturedQueries += limit to beforeSeq
                val payload = if (beforeSeq == null) {
                    """
                    {
                      "roomId": "$roomId",
                      "messages": [
                        {"messageId":"m-41","roomId":"$roomId","senderRole":"user","content":"질문 41","seqOrder":41,"turnSeq":20,"createdAt":1796214041000},
                        {"messageId":"m-42","roomId":"$roomId","senderRole":"assistant","senderBotId":"bot-a","content":"답변 42","seqOrder":42,"turnSeq":20,"durationMs":2100,"createdAt":1796214042000}
                      ],
                      "hasMore": true,
                      "nextBeforeSeq": "41",
                      "totalCount": 42
                    }
                    """.trimIndent()
                } else {
                    """
                    {
                      "roomId": "$roomId",
                      "items": [
                        {"messageId":"m-39","roomId":"$roomId","senderRole":"user","content":"질문 39","seqOrder":39,"turnSeq":19,"createdAt":1796214039000},
                        {"messageId":"m-40","roomId":"$roomId","senderRole":"assistant","senderBotId":"bot-b","content":"답변 40","seqOrder":40,"turnSeq":19,"createdAt":1796214040000}
                      ],
                      "hasMore": false,
                      "nextBeforeSeq": null,
                      "totalCount": 42
                    }
                    """.trimIndent()
                }
                return Response.success(json.decodeFromString(RoomMessagesPageResponseDto.serializer(), payload))
            }
        }
        val realtime = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = emptyFlow()
        }
        val repo = directory.roomRepository(FakeHostRepository(), api, realtime)

        val firstPage = repo.listRoomMessagesPage("room-paged", beforeSeq = null, limit = 40).getOrThrow()
        assertEquals(listOf("m-41", "m-42"), firstPage.messages.map { it.messageId })
        assertEquals(listOf(41, 42), firstPage.messages.map { it.seqOrder })
        assertTrue(firstPage.hasMore)
        assertEquals("41", firstPage.nextBeforeSeq)
        assertEquals(42, firstPage.totalCount)

        val olderPage = repo.listRoomMessagesPage("room-paged", beforeSeq = firstPage.nextBeforeSeq, limit = 40).getOrThrow()
        assertEquals(listOf("m-39", "m-40"), olderPage.messages.map { it.messageId })
        assertFalse(olderPage.hasMore)
        assertNull(olderPage.nextBeforeSeq)
        assertEquals(listOf(40 to null, 40 to "41"), capturedQueries)
    }

    @Test
    fun mapsRoomOwnerCardDecisionEvidenceMissingEnvelopeLegacyNullAndFallback() {
        val richCardJson = json.parseToJsonElement(
            """
            {
              "cardId": "card-ev-1",
              "kind": "action_proposal",
              "roomId": "room-1",
              "reason": "구현 방향 결정",
              "status": "pending",
              "optionsJson": "[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"브랜치 시작\",\"impact\":[{\"text\":\"1개 파일 수정\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"a.rs\",\"line\":12}]}],\"pros\":[{\"text\":\"근거 없는 장점\"}]}]",
              "evidenceJson": "{\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"범위 최소\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"a.rs\",\"line\":12}]},\"triangulation\":{\"mode\":\"auto\",\"independence\":\"cross_provider\",\"outcome\":\"agree\",\"votes\":[{\"source\":\"proposer\",\"optionId\":\"opt-1\",\"reason\":\"최소 변경\"},{\"source\":\"provider:other\",\"optionId\":\"opt-1\",\"reason\":\"동의\"}]}}"
            }
            """.trimIndent(),
        )
        val richCard = DeskMappers.mapRoomOwnerCard(richCardJson, "room-1")!!
        assertEquals(RoomCardEvidenceState.PRESENT, richCard.evidenceState)
        assertEquals(1, richCard.options.single().claims.impact.size)
        assertTrue(richCard.options.single().claims.pros.isEmpty())
        assertEquals("opt-1", richCard.evidence.recommendation?.optionId)
        assertEquals("no_evidence", richCard.evidence.unverified.single().code)
        assertEquals(TriangulationOutcome.AGREE, richCard.evidence.triangulation?.parsedOutcome)
        assertEquals(TriangulationIndependence.CROSS_PROVIDER, richCard.evidence.triangulation?.parsedIndependence)

        val missingCard = DeskMappers.mapRoomOwnerCard(
            json.parseToJsonElement("""{"cardId":"card-empty","kind":"action_proposal","status":"pending","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":"{}"}"""),
            "room-1",
        )!!
        assertEquals(RoomCardEvidenceState.MISSING_EVIDENCE, missingCard.evidenceState)

        val legacyCard = DeskMappers.mapRoomOwnerCard(
            json.parseToJsonElement("""{"cardId":"card-old","kind":"action_proposal","status":"pending","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":null}"""),
            "room-1",
        )!!
        assertEquals(RoomCardEvidenceState.LEGACY, legacyCard.evidenceState)

        val malformedCard = DeskMappers.mapRoomOwnerCard(
            json.parseToJsonElement("""{"cardId":"card-bad","kind":"action_proposal","status":"pending","optionsJson":"[{\"optionId\":\" opt-1\\u202E \",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\\u001B\",\"pros\":\"oops\"}]","evidenceJson":"{\"triangulation\":{\"outcome\":\"future_unknown\"}}"}"""),
            "room-1",
        )!!
        assertEquals(RoomCardEvidenceState.LEGACY, malformedCard.evidenceState)
        assertEquals(1, malformedCard.options.size)
        assertEquals("opt-1", malformedCard.options.single().optionId)
        assertEquals("저장", malformedCard.options.single().label)
        assertNull(malformedCard.evidence.triangulation)

        listOf("\"{broken\"", "\"null\"", "\"[]\"", "\"123\"", "\"{\\\"futureField\\\":1}\"", "123", "[]").forEach { rawEv ->
            val card = DeskMappers.mapRoomOwnerCard(
                json.parseToJsonElement("""{"cardId":"card-deg","kind":"action_proposal","status":"pending","optionsJson":"[]","evidenceJson":$rawEv}"""),
                "room-1",
            )!!
            assertEquals("Expected LEGACY for evidenceJson=$rawEv", RoomCardEvidenceState.LEGACY, card.evidenceState)
        }
        val snakeFallbackCard = DeskMappers.mapRoomOwnerCard(
            json.parseToJsonElement("""{"cardId":"card-snake","kind":"action_proposal","status":"pending","optionsJson":"[]","evidenceJson":null,"evidence_json":"{}"}"""),
            "room-1",
        )!!
        assertEquals(RoomCardEvidenceState.MISSING_EVIDENCE, snakeFallbackCard.evidenceState)
    }
}
