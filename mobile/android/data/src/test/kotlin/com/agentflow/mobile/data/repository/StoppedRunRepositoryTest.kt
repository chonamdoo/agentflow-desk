package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalOutcome
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BriefingSummary
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.isStoppedRunWithoutRecord
import com.agentflow.mobile.core.model.stoppedRunTarget
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.dto.CancelStoppedRunRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketRequestDto
import com.agentflow.mobile.core.network.dto.IssueBotTicketResponseDto
import com.agentflow.mobile.core.network.dto.TicketDispatchResponseDto
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

@OptIn(ExperimentalCoroutinesApi::class)
class StoppedRunRepositoryTest {

    private val json = NetworkModule.provideJson()

    private fun card(id: String, run: String, source: String = "needs_you_run", actionClass: String = "resume_run") =
        """{"cardId":"$id","approvalId":"$id","kind":"question","botId":"bot-1","botName":"처음 보는 봇","runId":"$run",""" +
            """"descriptor":{"tool":"local-llm","actionClass":"$actionClass","target":"$run"},"policyEpoch":1,""" +
            """"createdAt":1764115200000,"source":"$source","questionOptions":["a"]}"""

    private fun record(id: String, run: String, actionClass: String) =
        """{"approvalId":"$id","botId":"bot-1","botName":"처음 보는 봇","runId":"$run","actionClass":"$actionClass",""" +
            """"status":"pending","payloadSha256":"${"a".repeat(64)}"}"""

    private inner class Desk(
        private val cards: List<String>,
        private val records: List<String> = emptyList(),
        private val reply: Response<TicketDispatchResponseDto> = Response.success(TicketDispatchResponseDto(ok = true)),
    ) : StubApiService() {
        val sent = mutableListOf<CancelStoppedRunRequestDto>()
        var gate = CompletableDeferred(Unit)
        var ticketsIssued = 0

        override suspend fun getBotApprovals(): Response<BotApprovalsResponseDto> = Response.success(
            json.decodeFromString<BotApprovalsResponseDto>(
                """{"approvals":[${records.joinToString(",")}],"cards":[${cards.joinToString(",")}]}""",
            ),
        )

        override suspend fun cancelStoppedRun(request: CancelStoppedRunRequestDto): Response<TicketDispatchResponseDto> {
            sent += request
            gate.await()
            return reply
        }

        override suspend fun issueBotTicket(request: IssueBotTicketRequestDto): Response<IssueBotTicketResponseDto> {
            ticketsIssued += 1
            return Response.error(400, "".toResponseBody(null))
        }
    }

    private fun hosts(scope: MobileScope): HostConnectionRepository = object : HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-desk",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            scope = scope.wire,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> =
            Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult =
            HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "cds_token"
        override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
    }

    private suspend fun load(desk: Desk): Pair<DeskSnapshot, List<BotApprovalItem>> {
        val store = ApprovalFeedStateStore()
        val repo = DeskSnapshotRepositoryImpl(hosts(MobileScope.MOBILE_STANDARD), desk, store, ApprovalDispatchLedger())
        val snapshot = repo.fetchSnapshot().getOrThrow()
        return snapshot to (store.state.value?.feedState as ApprovalFeedState.Loaded).items
    }

    private fun cancel(item: BotApprovalItem, scope: ApprovalScopeChoice = ApprovalScopeChoice.REJECT) =
        ApprovalDecision(approvalId = item.approvalId, scope = scope, stoppedRun = item.stoppedRunTarget)

    private fun repository(desk: Desk, scope: MobileScope = MobileScope.MOBILE_STANDARD) =
        ApprovalRepositoryImpl(hosts(scope), desk, FakeSigner())

    private suspend fun ApprovalRepositoryImpl.send(decision: ApprovalDecision): ApprovalOutcome =
        resolveApproval(decision).getOrThrow()

    private val one = listOf(card("needs_you:r1", "r1"))

    @Test
    fun aStoppedRunIsListedOnceWithOrWithoutAnApprovalRecord() = runTest {
        val desk = Desk(
            cards = listOf(
                card("ask-3", "r3"),
                card("needs_you:r1", "r1"),
                card("needs_you:r2", "r2", source = "bot_approval"),
                card("needs_you:r4", "r4", actionClass = "write_local"),
            ),
            records = listOf(
                record("ask-3", "r3", "resume_run"),
                record("ask-old", "r1", "resume_run"),
                record("ask-5", "r1", "write_local"),
            ),
        )

        val (snapshot, items) = load(desk)

        assertEquals(listOf("ask-5", "ask-3", "needs_you:r1"), items.map { it.approvalId })
        assertEquals(listOf(false, true, true), items.map { it.stoppedRun })
        assertEquals(listOf(false, false, true), items.map { it.isStoppedRunWithoutRecord })
        assertEquals(ActionClass.WRITE_EXTERNAL, items.last().descriptor.actionClass)
        assertEquals(3, BoardProjection.project(snapshot.boardCards, BoardFilter.ALL).titleCount)
        val row = snapshot.boardCards.single { it.approvalId == "needs_you:r1" }
        assertEquals("처음 보는 봇", row.title)
        assertNull(row.kindTag)
        assertFalse(row.meta.contains("만료"))
        val lines = BriefingSummary.lines(snapshot.boardCards, items.filter { it.stoppedRun }, 1_764_115_260_000L)
        assertFalse(lines.any { it.startsWith("가장 오래 기다린") })
    }

    @Test
    fun stoppedRunsOfEveryProviderAreListed() = runTest {
        val tools = listOf("claude", "codex", "agy", "local-llm")
        val cards = tools.map { card("needs_you:run-$it", "run-$it").replace("\"tool\":\"local-llm\"", "\"tool\":\"$it\"") }

        val items = load(Desk(cards)).second

        assertEquals(tools, items.map { it.descriptor.toolName })
        assertTrue(items.all { it.stoppedRun })
    }

    @Test
    fun tappingCancelTwiceSendsOneAnswerWithoutATicket() = runTest {
        val desk = Desk(one)
        val item = load(desk).second.single()
        val repo = repository(desk)
        desk.gate = CompletableDeferred()

        val first = async { repo.send(cancel(item)) }
        runCurrent()
        val second = repo.send(cancel(item))
        desk.gate.complete(Unit)

        assertEquals(AfExitCode.BUSY, second.exitCode)
        assertTrue(first.await().accepted)
        assertEquals(0, desk.ticketsIssued)
        val body = json.parseToJsonElement(json.encodeToString(desk.sent.single())).jsonObject
        assertEquals(
            mapOf("kind" to "answer", "botId" to "bot-1", "runId" to "r1", "selectedOption" to "cancel"),
            body.mapValues { it.value.jsonPrimitive.content },
        )
    }

    @Test
    fun aViewOnlyPhoneSendsNothing() = runTest {
        val desk = Desk(one)
        val item = load(desk).second.single()

        val outcome = repository(desk, MobileScope.MOBILE_READONLY).send(cancel(item))

        assertFalse(outcome.accepted)
        assertTrue(desk.sent.isEmpty())
    }

    @Test
    fun aStoppedRunCannotBeApproved() = runTest {
        val desk = Desk(one)
        val item = load(desk).second.single()

        val outcome = repository(desk).send(cancel(item, ApprovalScopeChoice.ONCE))

        assertFalse(outcome.accepted)
        assertTrue(desk.sent.isEmpty())
        assertEquals(0, desk.ticketsIssued)
    }

    @Test
    fun aRefusedCancelShowsTheServerReason() = runTest {
        val refusal = """{"error":{"code":"needs_you_run_not_found","message":"No matching NEEDS_YOU bot run found"}}"""
        val desk = Desk(one, reply = Response.error(404, refusal.toResponseBody(null)))
        val item = load(desk).second.single()

        val outcome = repository(desk).send(cancel(item))

        assertFalse(outcome.accepted)
        assertEquals("이미 취소됐거나 끝난 실행입니다", outcome.detail)
    }

    @Test
    fun aStoppedRunKeepsWhatTheBotWrote() = runTest {
        val asked = card("needs_you:r1", "r1").replace("\"questionOptions\"", "\"botExplanation\":\"어느 파일을 고칠까요?\",\"questionOptions\"")

        val item = load(Desk(listOf(asked))).second.single()

        assertEquals("어느 파일을 고칠까요?", item.botProseNote)
    }
}
