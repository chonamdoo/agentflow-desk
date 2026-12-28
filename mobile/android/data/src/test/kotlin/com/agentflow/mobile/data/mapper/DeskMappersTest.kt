package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.SessionMessageTurnState
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.core.network.dto.AfCardDto
import com.agentflow.mobile.core.network.dto.AfProjectStateDto
import com.agentflow.mobile.core.network.dto.AfRunDto
import com.agentflow.mobile.core.network.dto.AfStateDto
import com.agentflow.mobile.core.network.dto.AfWaitingDto
import com.agentflow.mobile.core.model.IncidentVisibility
import com.agentflow.mobile.core.network.dto.BotDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.UsageReportDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.QueuedMessageDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionWindowResponseDto
import kotlinx.serialization.json.Json
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeskMappersTest {
    private fun message(id: String, position: Int, thread: String = "t-root") =
        """{"sessionId":"s1","threadId":"$thread","turnId":"turn-$id","position":$position,""" +
            """"item":{"id":"$id","kind":"user_message","input":{"text":"$id"}}}"""

    private fun window(older: List<String>, latest: List<String>, earlierTurns: Int, hasMore: Boolean) =
        DeskMappers.mapSessionWindow(
            Json { ignoreUnknownKeys = true }.decodeFromString(
                SessionWindowResponseDto.serializer(),
                """{"session":{"id":"s1","provider":"zz-local-llm"},"items":[${latest.joinToString(",")}],""" +
                    """"focused":{"items":[${older.joinToString(",")}]},"earlierTurns":$earlierTurns,"hasMoreTurns":$hasMore}""",
            ),
            "s1",
        )

    @Test
    fun aFarSearchHitComesWithAGapBeforeTheRecentTurns() {
        val detail = window(listOf(message("old", 1)), listOf(message("new1", 50), message("new2", 51)), 5, true)
        assertEquals(listOf("old", "new1", "new2"), detail.messages.map { it.messageId })
        assertEquals("new1", detail.resumesAtMessageId)
        assertTrue(detail.hasEarlierTurns)
    }

    @Test
    fun noGapLineWhenNoTurnWasSkipped() {
        val onlyOne = window(listOf(message("old", 1)), listOf(message("new", 9)), 1, true)
        assertNull(onlyOne.resumesAtMessageId)
        assertFalse(onlyOne.hasEarlierTurns)
        val touching = window(listOf(message("old", 8)), listOf(message("new", 9)), 3, true)
        assertNull(touching.resumesAtMessageId)
        assertTrue(touching.hasEarlierTurns)
        val recentOnly = window(emptyList(), listOf(message("new", 9)), 0, false)
        assertNull(recentOnly.resumesAtMessageId)
        assertFalse(recentOnly.hasEarlierTurns)
    }

    @Test
    fun aHitInsideAHelpersTurnComesWithItsTurn() {
        val older = listOf(message("root", 1), message("child-hit", 2, "t-child"))
        val detail = window(older, listOf(message("new", 90)), 4, true)
        assertTrue(detail.messages.any { it.messageId == "child-hit" })
        assertEquals("new", detail.resumesAtMessageId)
    }

    @Test
    fun sessionWindowMergesFocusedAndRecentTurnsAndQueuedMessages() {
        val dto = Json { ignoreUnknownKeys = true }.decodeFromString(
            SessionWindowResponseDto.serializer(),
            """{"session":{"id":"s1","provider":"zz-local-llm"},""" +
                """"turns":[{"id":"turn-q","status":"queued"}],""" +
                """"items":[${message("q", 10)}],""" +
                """"focused":{"turns":[{"id":"turn-old","status":"cancelled"}],"items":[${message("old", 1)}]},""" +
                """"earlierTurns":4,"hasMoreTurns":true}""",
        )
        val queued = listOf(
            QueuedMessageDto(
                id = "qm-1",
                sessionId = "s1",
                input = Json.parseToJsonElement("""{"text":"대기 중 질문"}"""),
                sender = "owner",
                createdAt = "2026-12-26T00:00:00Z",
                editable = true,
            ),
        )
        val detail = DeskMappers.mapSessionWindow(dto, "s1", queued)
        assertEquals(SessionMessageTurnState.CANCELLED, detail.messages.first { it.messageId == "old" }.turnState)
        assertEquals(SessionMessageTurnState.QUEUED, detail.messages.first { it.messageId == "q" }.turnState)
        assertEquals(listOf("qm-1"), detail.queuedMessages.map { it.messageId })
        assertEquals("대기 중 질문", detail.queuedMessages.single().text)
    }

    @Test
    fun missingAndUnpricedCostsStayUnknownButReportedZeroIsReal() {
        fun usage(totals: String) = DeskMappers.mapUsage(
            Json.decodeFromString(UsageReportDto.serializer(), """{"days":["2026-11-20"],"totals":$totals}"""),
            null,
            null,
        )
        assertNull(usage("{}").totalCostUsd)
        assertNull(usage("""{"costUsd":0,"unpricedTurns":1}""").totalCostUsd)
        assertNull(usage("""{"costUsd":1.5,"unpricedTurns":1}""").totalCostUsd)
        assertEquals(0.0, usage("""{"costUsd":0,"unpricedTurns":0}""").totalCostUsd)
        assertEquals(1.5, usage("""{"costUsd":1.5}""").totalCostUsd)
    }

    @Test
    fun identicalNamesDoNotMixSessionsOrResurfaceArchivedWork() {
        val sessions = listOf(
            SessionDto("one", "a", role = "agent"),
            SessionDto("two", "b", role = "pm"),
            SessionDto("three", "a", status = "archived"),
            SessionDto("four", "b", archivedAt = "2026-11-20"),
            SessionDto("five", "c"),
            SessionDto("   ", "a"),
        )
        val projects = DeskMappers.mapRegisteredProjects(
            listOf(
                ProjectDto("a", "같은 이름", pinned = true),
                ProjectDto("b", "같은 이름"),
                ProjectDto("c", "같은 이름", archivedAt = "2026-11-20"),
            ),
            sessions,
        ).associateBy { it.projectId }
        assertEquals(setOf("a", "b"), projects.keys)
        assertTrue(projects.getValue("a").pinned)
        assertEquals("one", projects.getValue("a").sessions.single().sessionId)
        assertEquals("two", projects.getValue("b").sessions.single().sessionId)
        assertEquals(
            setOf("one", "two", "three", "four", "five"),
            DeskMappers.mapKnownSessionIds(sessions),
        )
    }

    @Test
    fun activeBotIsAvailableUntilARunStarts() {
        val missingSlug = DeskMappers.mapBot(BotDto("b", state = "active"))
        assertEquals(CardState.IDLE, missingSlug.cardState)
        assertFalse(missingSlug.hasServerSlug)
        assertTrue(DeskMappers.mapBot(BotDto("b", slug = "b", state = "active")).hasServerSlug)
        assertEquals(CardState.WORKING, DeskMappers.mapBot(BotDto("b", state = "running")).cardState)
    }

    private val now = 1_700_000_000_000L

    private val approval = BotApprovalItem(
        approvalId = "appr-1",
        botId = "bot-fin",
        botDisplayName = "Finance Recon",
        runId = "run_91c4",
        actionId = "act-1",
        descriptor = ActionDescriptor(
            toolName = "pay.invoice",
            actionClass = ActionClass.FINANCIAL,
            target = "Vendor A",
            payloadSha256 = "a".repeat(64),
            policyEpoch = 7,
            reversible = false,
            tainted = false,
        ),
        botProseNote = "",
        createdAtEpochMs = now - 11 * 60_000L,
        expiresAtEpochMs = now + 5 * 60_000L,
    )

    private val af = AfStateDto(
        projects = listOf(
            AfProjectStateDto(
                id = "agentflow-core",
                cards = listOf(AfCardDto(key = "k1", title = "#142 게이트 통과", run = "run_142", cardState = "READY_TO_MERGE")),
                runs = listOf(
                    AfRunDto(
                        run = "run_142",
                        cardState = "READY_TO_MERGE",
                        actions = listOf(Json.parseToJsonElement("""{"op":"approve","argv":["continue","--run","run_142"]}""")),
                        waiting = AfWaitingDto(kind = "ci"),
                    ),
                    AfRunDto(
                        run = "run_brief",
                        cardState = "WORKING",
                        waiting = AfWaitingDto(kind = "provider_backoff", retryAt = now, retries = 2),
                    ),
                ),
            ),
        ),
    )

    @Test
    fun boardCombinesPendingApprovalsAndLedgerRuns() {
        val cards = DeskMappers.mapBoard(af, listOf(approval), now, ZoneOffset.UTC)
        val pay = cards.first { it.approvalId == "appr-1" }
        assertEquals("pay.invoice → Vendor A", pay.title)
        assertEquals("5분 뒤 만료 · 지문 인증 필수 · 11분 대기", pay.meta)
        assertEquals(CardState.NEEDS_YOU, pay.cardState)
        assertEquals(WaitingKind.HUMAN, pay.waitingKind)
        assertEquals("결제", pay.kindTag)
        assertEquals("확인", pay.source)

        val merge = cards.first { it.runId == "run_142" }
        assertEquals("#142 게이트 통과", merge.title)
        assertEquals(CardState.READY_TO_MERGE, merge.cardState)
        assertEquals("승인", merge.kindTag)
        assertEquals("작업", merge.source)

        val backoff = cards.first { it.runId == "run_brief" }
        assertEquals(WaitingKind.PROVIDER_BACKOFF, backoff.waitingKind)
        assertEquals("재시도 예정 22:13 · 2회 재시도", backoff.meta)
    }

    @Test
    fun boardTitleCountsDecisionsNotBackoff() {
        val cards = DeskMappers.mapBoard(af, listOf(approval), now, ZoneOffset.UTC)
        val view = BoardProjection.project(cards, BoardFilter.ALL)
        assertEquals(2, view.titleCount)
        assertEquals(1, view.notFailures.size)
    }

    @Test
    fun emptyLedgerGivesEmptyBoardNotSampleData() {
        assertTrue(DeskMappers.mapBoard(null, emptyList(), now).isEmpty())
    }

    @Test
    fun afExitCodesMapToServerAuthoredOutcomes() {
        val ok = DeskMappers.mapAfExit("a", 0, timedOut = false)
        assertTrue(ok.accepted)
        assertTrue(ok.awaitingSnapshot)
        val busy = DeskMappers.mapAfExit("a", 3, timedOut = false)
        assertFalse(busy.accepted)
        assertEquals("잠시 바쁨 · 잠시 후 다시 시도하세요", busy.detail)
        assertEquals(AfExitCode.BUSY, DeskMappers.mapAfExit("a", 0, timedOut = true).exitCode)
        val missingTimedOut = DeskMappers.mapAfExit("a", null, timedOut = true)
        assertFalse(missingTimedOut.accepted)
        assertTrue(missingTimedOut.awaitingSnapshot)
        assertEquals("결과를 확인하지 못했어요. 접수됐을 수 있으니 새 상태를 확인해 주세요.", missingTimedOut.detail)
        assertEquals(AfExitCode.CONFIG_ERROR, DeskMappers.mapAfExit("a", 78, timedOut = false).exitCode)
        assertTrue(DeskMappers.mapAfExit("a", 4, timedOut = false).accepted)
        assertFalse(DeskMappers.mapAfExit("a", 2, timedOut = false).accepted)
    }

    @Test
    fun epochUnitsAreNormalisedAndInstantsParsed() {
        assertEquals(1_700_000_000_000L, DeskMappers.normalizeEpochMs(1_700_000_000L))
        assertEquals(1_700_000_000_000L, DeskMappers.normalizeEpochMs(1_700_000_000_000L))
        assertEquals(1_700_000_000_000L, DeskMappers.parseInstantMs("2023-11-14T22:13:20Z"))
        assertNull(DeskMappers.parseInstantMs("not a date"))
        assertNull(DeskMappers.parseInstantMs(null))
    }

    @Test
    fun threadBotsReflectPendingApprovalsAndEstop() {
        val bot = BotSummary(
            botId = "bot-fin", slug = "fin", displayName = "Finance Recon", role = "finance",
            cardState = CardState.WORKING, characterState = BotCharacterState.WORKING,
            hueSlot = AgentHueSlot.SLOT_1, policyEpoch = 7,
        )
        val normal = DeskMappers.mapThreadBots(listOf(bot), listOf(approval), estopped = false).single()
        assertEquals(1, normal.pendingCount)
        assertEquals(CardState.NEEDS_YOU, normal.cardState)
        val halted = DeskMappers.mapThreadBots(listOf(bot), emptyList(), estopped = true).single()
        assertEquals(CardState.BLOCKED, halted.cardState)
        assertEquals(BotCharacterState.ESTOPPED, halted.characterState)
    }

    private fun incidents(body: String) =
        DeskMappers.mapIncidents(Json.decodeFromString(IncidentsOverviewDto.serializer(), body))

    @Test
    fun rawMergePreservesExplicitReasonAndPrivacyWhenTitleOnlyDraftOverlapsPrivateIncident() {
        val sameAuthorityPrivate = incidents(
            """{"privateDrafts":[{"id":"inc-r3","title":"제목만 있는 비공개 초안"}],
                "incidents":[{"id":"inc-r3","private":true,"contract_id":"C26A","reason_code":"PRIVATE_TOKEN_LEAK","unique_occurrence_count":4}]}""",
        )
        assertTrue(sameAuthorityPrivate.shareable.isEmpty())
        val r3Row = sameAuthorityPrivate.privateDrafts.single()
        assertEquals("inc-r3", r3Row.draftId)
        assertTrue(r3Row.isPrivate)
        assertEquals(IncidentVisibility.PRIVATE, r3Row.visibility)
        assertEquals("PRIVATE_TOKEN_LEAK", r3Row.reasonCode)
        assertEquals("PRIVATE_TOKEN_LEAK", r3Row.explicitReasonCode)
        assertEquals("제목만 있는 비공개 초안", r3Row.title)
        assertEquals("C26A", r3Row.contractId)
        assertEquals(4, r3Row.occurrenceCount)

        val crossAuthorityOverlap = incidents(
            """{"drafts":{"inc-cross":{"id":"inc-cross","title":"공개 초안 제목만 있음","owner_repo":"desk"}},
                "incidents":[{"id":"inc-cross","private":true,"reason_code":"EXPLICIT_PRIVATE_REASON","status":"confirmed","unique_occurrence_count":2}]}""",
        )
        assertTrue(crossAuthorityOverlap.shareable.isEmpty())
        val crossRow = crossAuthorityOverlap.privateDrafts.single()
        assertEquals("inc-cross", crossRow.draftId)
        assertTrue(crossRow.isPrivate)
        assertEquals(IncidentVisibility.PRIVATE, crossRow.visibility)
        assertEquals("EXPLICIT_PRIVATE_REASON", crossRow.reasonCode)
        assertEquals("EXPLICIT_PRIVATE_REASON", crossRow.explicitReasonCode)
        assertEquals("공개 초안 제목만 있음", crossRow.title)
        assertEquals("agentflow-desk", crossRow.ownerRepoLabel)
        assertEquals("확인됨", crossRow.statusLabel)
        assertEquals(2, crossRow.occurrenceCount)
    }

    @Test
    fun sameAuthorityRawMergeResolvesExplicitReasonOverTitleAndSummaryBeforeDisplay() {
        val shareableMerged = incidents(
            """{"drafts":{"s-1":{"title":"초안 제목","summary":"초안 요약"}},
                "incidents":[{"id":"s-1","reason_code":"NET_TIMEOUT"}]}""",
        )
        val shareableRow = shareableMerged.shareable.single()
        assertFalse(shareableRow.isPrivate)
        assertEquals(IncidentVisibility.SHAREABLE, shareableRow.visibility)
        assertEquals("NET_TIMEOUT", shareableRow.reasonCode)
        assertEquals("NET_TIMEOUT", shareableRow.explicitReasonCode)
        assertEquals("초안 제목", shareableRow.title)
        assertEquals("초안 요약", shareableRow.summary)

        val privateSummaryVsPublicTitle = incidents(
            """{"privateDrafts":[{"id":"p-1","summary":"비공개 요약"}],
                "drafts":{"p-1":{"title":"오래된 공개 제목"}}}""",
        )
        assertTrue(privateSummaryVsPublicTitle.shareable.isEmpty())
        val privateRow = privateSummaryVsPublicTitle.privateDrafts.single()
        assertTrue(privateRow.isPrivate)
        assertEquals("비공개 요약", privateRow.reasonCode)
        assertNull(privateRow.explicitReasonCode)

        val privateSummaryAndPrivateTitle = incidents(
            """{"privateDrafts":[{"id":"p-2","summary":"비공개 요약"}],
                "incidents":[{"id":"p-2","private":true,"title":"비공개 제목"}]}""",
        )
        assertTrue(privateSummaryAndPrivateTitle.shareable.isEmpty())
        assertEquals("비공개 제목", privateSummaryAndPrivateTitle.privateDrafts.single().reasonCode)
    }

    @Test
    fun incidentStoreUsesDraftDetailsWithoutCountingTheProjectionTwice() {
        val overview = incidents(
            """{"drafts":{"a":{"id":"a","data":{"summary":"timeout","ownerRepo":"desk","uniqueOccurrenceCount":3}},
                "b":{"data":{"visibility":"private"}}},"incidents":[{"id":"a"},{"id":"b"},{"id":"c","data":{"isPrivate":true}}]}""",
        )
        val draft = overview.shareable.single()
        assertEquals("a", draft.draftId)
        assertEquals("timeout", draft.reasonCode)
        assertEquals("agentflow-desk", draft.ownerRepoLabel)
        assertEquals(3, draft.occurrenceCount)
        assertEquals(listOf("b", "c"), overview.privateDrafts.map { it.draftId })
        assertNull(overview.privateDrafts.first().occurrenceCount)
        assertEquals("발생 횟수 미확인", overview.privateDrafts.first().formatMetaLabel())
    }

    @Test
    fun emptyDraftStoreIsValidButMalformedRowsFailClosed() {
        val empty = incidents("""{"drafts":{},"incidents":[]}""")
        assertTrue(empty.shareable.isEmpty() && empty.privateDrafts.isEmpty())
        assertEquals("x", incidents("""{"incidents":[{"id":"x"}]}""").shareable.single().draftId)
        val malformedPayloads = listOf(
            """{}""",
            """{"drafts":5}""",
            """{"drafts":{"a":false}}""",
            """{"drafts":{"   ":{}}}""",
            """{"drafts":{"a":{"id":"   "}}}""",
            """{"drafts":[{}]}""",
            """{"drafts":{"a":{"id":"b"}}}""",
            """{"incidents":{}}""",
            """{"drafts":{},"unobserved":"bad"}""",
            """{"drafts":{},"publishSupported":"true"}""",
            """{"drafts":{"a":{"private":"false"}}}""",
            """{"drafts":{"a":{"visibility":123}}}""",
            """{"drafts":{"a":{"unique_occurrence_count":-1}}}""",
            """{"drafts":{"a":{"unique_occurrence_count":3.5}}}""",
        )
        for (body in malformedPayloads) {
            assertTrue(
                "Expected failure for $body",
                runCatching { incidents(body) }.exceptionOrNull() is IllegalArgumentException,
            )
        }
    }

    @Test
    fun privateProjectionCannotEscapeThroughAnOlderPublicCopyOrNullPrivacyFlag() {
        val draft = """{"drafts":{"x":{"owner_repo":null,"data":{"ownerRepo":"desk"},"unique_occurrence_count":3,"linked_issue":"desk#12"}}"""
        val privateProjections = listOf(
            """"incidents":[{"id":"x","private":true}]""",
            """"privateDrafts":[{"id":"x","visibility":"shareable","private":false}]""",
            """"incidents":[{"id":"x","visibility":null}]""",
            """"incidents":[{"id":"x","private":null}]""",
            """"incidents":[{"id":"x","visibility":"restricted"}]""",
        )
        for (other in privateProjections) {
            val overview = incidents("$draft,$other}")
            assertTrue("Leaked shareable for $other", overview.shareable.isEmpty())
            val row = overview.privateDrafts.single()
            assertEquals("x", row.draftId)
            assertTrue(row.isPrivate)
            assertEquals(3, row.occurrenceCount)
            assertEquals("desk#12", row.linkedIssue)
            assertEquals("이슈 연결", row.statusLabel)
            assertEquals("agentflow-desk", row.ownerRepoLabel)
        }
    }

    @Test
    fun explicitPrivateFieldsWinBeforePublicFallbackRegardlessOfProjectionOrder() {
        val overview = incidents(
            """{"privateDrafts":[{"id":"x","status":"confirmed","contract_id":"C26"}],
                "drafts":{"x":{"status":"investigating","contract_id":"C01","title":"old","unique_occurrence_count":1},
                          "y":{"owner_repo":"core","unique_occurrence_count":1,"status":"investigating"}},
                "incidents":[{"id":"x","private":true,"reason_code":"E","unique_occurrence_count":3},
                             {"id":"y","private":true,"owner_repo":"desk","unique_occurrence_count":5,"status":"confirmed"}]}""",
        )
        assertTrue(overview.shareable.isEmpty())
        val x = overview.privateDrafts.single { it.draftId == "x" }
        assertEquals("확인됨", x.statusLabel)
        assertEquals("C26", x.contractId)
        assertEquals("E", x.reasonCode)
        assertEquals(3, x.occurrenceCount)
        val y = overview.privateDrafts.single { it.draftId == "y" }
        assertEquals("agentflow-desk", y.ownerRepoLabel)
        assertEquals(5, y.occurrenceCount)
        assertEquals("확인됨", y.statusLabel)
    }

    @Test
    fun nullDraftFieldsRemainUnknownDistinctFromZeroAndConflictingIdentitiesFailClosed() {
        val unknown = incidents("""{"drafts":{"x":{"data":null,"unique_occurrence_count":null}}}""").shareable.single()
        assertNull(unknown.occurrenceCount)
        assertEquals("발생 횟수 미확인", unknown.formatMetaLabel())

        val zero = incidents("""{"drafts":{"z":{"unique_occurrence_count":0}}}""").shareable.single()
        assertEquals(0, zero.occurrenceCount)
        assertEquals("발생 0건", zero.formatMetaLabel())

        for (other in listOf("""{"id":"i","draft_id":"x","private":true}""", """{"id":"x","data":{"draftId":"i"}}""", """{"id":"x","unique_occurrence_count":"3"}""")) {
            assertTrue(runCatching { incidents("""{"drafts":{"x":{}},"incidents":[$other]}""") }.exceptionOrNull() is IllegalArgumentException)
        }
    }

    @Test
    fun trimsWhitespacePaddedIdentitiesWithoutPublicLeak() {
        val paddedOverlap = incidents(
            """{"drafts":{"inc-1":{"id":"inc-1","title":"제목만 있는 초안"}},
                "incidents":[{"id":" inc-1 ","private":true,"reason_code":"TRIM_PRIVACY_GUARD"}]}""",
        )
        assertTrue(paddedOverlap.shareable.isEmpty())
        val row = paddedOverlap.privateDrafts.single()
        assertEquals("inc-1", row.draftId)
        assertTrue(row.isPrivate)
        assertEquals("TRIM_PRIVACY_GUARD", row.reasonCode)

        val paddedServerRecord = incidents(
            """{"drafts":{"  inc-2  ":{"id":"inc-2","data":{"draftId":" inc-2 ","reason_code":"SERVER_TRIM_OK"}}}}""",
        )
        assertEquals("inc-2", paddedServerRecord.shareable.single().draftId)
        assertEquals("SERVER_TRIM_OK", paddedServerRecord.shareable.single().reasonCode)
    }

    @Test
    fun rejectsMalformedPrivacyFieldsEvenWhenEarlierFlagOrContainerAlreadyMarksPrivate() {
        val shortCircuitPayloads = listOf(
            """{"privateDrafts":[{"id":"p1","visibility":123}]}""",
            """{"privateDrafts":[{"id":"p2","data":{"private":"false"}}]}""",
            """{"drafts":{"p3":{"visibility":"private","private":"false"}}}""",
            """{"drafts":{"p4":{"private":true,"data":{"visibility":999}}}}""",
        )
        for (body in shortCircuitPayloads) {
            assertTrue(
                "Expected fail-closed rejection for $body",
                runCatching { incidents(body) }.exceptionOrNull() is IllegalArgumentException,
            )
        }
    }

    @Test
    fun incidentsKeepPrivateDraftsApartAndCountUnobserved() {
        val overview = incidents(
            """{"drafts":[{"draft_id":"drf_1","owner_repo":"core","linked_issue":"agentflow-core#12","unique_occurrence_count":12}],
                "privateDrafts":[{"draft_id":"drf_2"}],"publishSupported":false}""",
        )
        assertEquals("이슈 연결", overview.shareable.single().statusLabel)
        assertEquals("agentflow-core", overview.shareable.single().ownerRepoLabel)
        assertTrue(overview.privateDrafts.single().isPrivate)
        assertFalse(overview.publishSupported)
        assertEquals(0, overview.unobservedCount)
    }

    @Test
    fun approvalSummaryFeedsDescriptorBoardCardAndKeepsAmount() {
        val dto = com.agentflow.mobile.core.network.dto.BotApprovalDto(
            approvalId = "apr_1", cardId = "apr:apr_1", botId = "bot-fin", botName = "Finance Recon", runId = "run_91c4",
            status = "pending",
            actionId = "act-1", actionClass = "financial", payloadSha256 = "b".repeat(64), policyEpoch = 7,
            createdAt = kotlinx.serialization.json.JsonPrimitive("2023-11-14T22:03:20Z"), expiresAtMs = now + 5 * 60_000L,
            summary = com.agentflow.mobile.core.network.dto.ApprovalSummaryDto(
                tool = "pay.invoice", target = "Vendor A",
                amount = com.agentflow.mobile.core.network.dto.ApprovalAmountDto(420000, "KRW", "₩420,000"),
                actionClass = "financial", sha256 = "b".repeat(64), epoch = 7, botName = "Finance Recon", createdAt = now - 60_000L,
            ),
        )
        val item = DeskMappers.mapApproval(dto, null)
        assertEquals("pay.invoice", item.descriptor.toolName)
        assertEquals("Vendor A", item.descriptor.target)
        assertEquals("₩420,000", item.summary?.amount?.display)
        assertEquals(420000L, item.summary?.amount?.minor)
        val card = DeskMappers.mapBoard(null, listOf(item), now).single()
        assertTrue(card.meta.startsWith("₩420,000 · "))
        assertEquals("pay.invoice → Vendor A", card.title)

        val plain = DeskMappers.mapApproval(dto.copy(summary = null), null)
        assertNull(plain.summary)
        assertEquals("act-1", plain.descriptor.toolName)
        assertFalse(DeskMappers.mapBoard(null, listOf(plain), now).single().meta.contains("₩"))
    }

    @Test
    fun parsesNumericAndIsoWireTimestampsAndDirectDescriptorOnBotApproval() {
        val dto = com.agentflow.mobile.core.network.dto.BotApprovalDto(
            approvalId = "apr_wire",
            botId = "bot-ops",
            botName = "Ops Bot",
            runId = "run_wire",
            actionId = "fallback.act",
            actionClass = "send",
            descriptor = com.agentflow.mobile.core.network.dto.NeedsYouDescriptorDto(
                tool = "slack.send",
                actionClass = "send",
                target = "C_TEST",
            ),
            payloadSha256 = "c".repeat(64),
            policyEpoch = 2,
            status = "pending",
            createdAt = kotlinx.serialization.json.JsonPrimitive(1797077379232L),
            expiresAt = kotlinx.serialization.json.JsonPrimitive("2026-12-12T12:24:39.232Z"),
        )
        val mapped = DeskMappers.mapApproval(dto, null)
        assertEquals("slack.send", mapped.descriptor.toolName)
        assertEquals("C_TEST", mapped.descriptor.target)
        assertEquals(1797077379232L, mapped.createdAtEpochMs)
        assertEquals(1797078279232L, mapped.expiresAtEpochMs)

        val secondsDto = dto.copy(
            createdAt = kotlinx.serialization.json.JsonPrimitive(1797077379L),
            expiresAt = kotlinx.serialization.json.JsonPrimitive(1797078279L),
        )
        val fromSeconds = DeskMappers.mapApproval(secondsDto, null)
        assertEquals(1797077379000L, fromSeconds.createdAtEpochMs)
        assertEquals(1797078279000L, fromSeconds.expiresAtEpochMs)

        val offsetDto = dto.copy(
            createdAt = kotlinx.serialization.json.JsonPrimitive("2026-12-12T21:09:39.232+09:00"),
            expiresAt = kotlinx.serialization.json.JsonPrimitive("2026-12-12T21:24:39.232+09:00"),
        )
        val fromOffset = DeskMappers.mapApproval(offsetDto, null)
        assertEquals(1797077379232L, fromOffset.createdAtEpochMs)
        assertEquals(1797078279232L, fromOffset.expiresAtEpochMs)
        assertEquals(1797078279232L, DeskMappers.parseInstantMs("2026-12-12T07:24:39.232-05:00"))
    }

    @Test
    fun primaryMapperOutputsContainNoRawInternalJargon() {
        val forbidden = listOf(
            Regex("\\borchestrator\\b", RegexOption.IGNORE_CASE),
            Regex("오케스트레이터"),
            Regex("\\bPM\\b"),
            Regex("\\baf\\b", RegexOption.IGNORE_CASE),
            Regex("run\\.done", RegexOption.IGNORE_CASE),
            Regex("\\bL[0-3]\\b"),
            Regex("codeden", RegexOption.IGNORE_CASE),
            Regex("no_git_sha", RegexOption.IGNORE_CASE),
            Regex("scope\\.grade", RegexOption.IGNORE_CASE),
            Regex("retry_at", RegexOption.IGNORE_CASE),
        )
        val boardCards = DeskMappers.mapBoard(af, listOf(approval), now, ZoneOffset.UTC)
        val bot = BotSummary(
            botId = "bot-code",
            slug = "coding",
            displayName = "코딩봇",
            role = "coding_coordinator",
            cardState = CardState.WORKING,
            characterState = BotCharacterState.WORKING,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 2,
        )
        val threadBot = DeskMappers.mapThreadBots(listOf(bot), emptyList(), estopped = false).single()
        val notification = DeskMappers.mapNotification(
            com.agentflow.mobile.core.network.dto.InboxItemDto(
                id = "n1",
                kind = "approval",
                title = "결제 확인 필요",
                status = "open",
            ),
        )
        val evidence = DeskMappers.mapEvidenceTargets(af, emptyList()).first()
        val outputs = buildList {
            boardCards.forEach { card ->
                add(card.title)
                add(card.meta)
                add(card.source)
                card.kindTag?.let(::add)
            }
            add(threadBot.displayName)
            add(threadBot.subtitle)
            add(notification.title)
            add(notification.kindTag)
            evidence.actions.forEach { add(it.label) }
        }
        assertEquals("코딩 봇", threadBot.subtitle)
        assertEquals("확인 필요", notification.kindTag)
        outputs.forEach { text ->
            forbidden.forEach { regex ->
                assertFalse("Forbidden token ${regex.pattern} found in '$text'", regex.containsMatchIn(text))
            }
        }
    }

    @Test
    fun mapUsagePreservesMultiAccountIdentityAndLabels() {
        val json = Json { ignoreUnknownKeys = true }
        val limits = json.decodeFromString(
            RateLimitsDto.serializer(),
            """
            {"windows":[
              {"provider":"claude","accountId":"acct-personal","accountLabel":"개인","windowId":"5h","label":"5시간 창","status":"ok","usedPercent":25.0},
              {"provider":"claude","accountId":"acct-work","windowId":"5h","label":"5시간 창","status":"warning","usedPercent":88.0},
              {"provider":"codex","windowId":"weekly","label":"주간 창","status":"ok","usedPercent":null}
            ]}
            """.trimIndent(),
        )
        val snapshot = DeskMappers.mapUsage(
            report = UsageReportDto(timezone = "UTC", days = listOf("2026-11-20")),
            limits = limits,
            budgets = null,
        )
        assertEquals(3, snapshot.windows.size)
        assertEquals(
            listOf("claude:acct-personal:5h", "claude:acct-work:5h", "codex:default:weekly"),
            snapshot.windows.map { it.key },
        )
        assertTrue(snapshot.windows[0].label.contains("개인"))
        assertTrue(snapshot.windows[1].label.contains("acct-work"))
        assertEquals("주간 창", snapshot.windows[2].label)
    }

    @Test
    fun factoryWorkerRefusalTitleIsShownForAProviderTheAppHasNeverSeen() {
        val title = "데모: 등록되지 않은 프로바이더예요: provider-from-the-future. 다른 프로바이더를 골라 주세요."
        val dto = Json { ignoreUnknownKeys = true }.decodeFromString(
            InboxItemDto.serializer(),
            """{"id":"factory:p1:worker:provider-from-the-future:unknown_provider","kind":"message","status":"open","title":"$title","body":"공장이 새 작업을 시작하지 않아요.","projectId":"p1","createdAt":"2026-12-22T00:00:00Z"}""",
        )
        val entry = DeskMappers.mapNotification(dto)
        assertEquals(title, entry.title)
        assertTrue(entry.isOpen)
        assertFalse(entry.isError)
        assertTrue(entry.kindTag.isNotBlank())
    }

    @Test
    fun attachStalledInboxItemDecodesToNeedsYouToneAndUnknownKindFallsBackSafely() {
        val json = Json { ignoreUnknownKeys = true }
        val stalledDto = json.decodeFromString(
            InboxItemDto.serializer(),
            """{"id":"af:p1:card-1:attach_stalled","kind":"attach_stalled","status":"open","notify":"needs_you","title":"워커 연결이 멈췄습니다","createdAt":"2026-12-06T00:00:00Z"}""",
        )
        val stalled = DeskMappers.mapNotification(stalledDto)
        assertEquals(CardState.NEEDS_YOU, stalled.cardState)
        assertEquals(StatusTone.NEEDS, stalled.cardState.tone)
        assertTrue(stalled.kindTag.isNotBlank())
        assertEquals("워커 연결 멈춤", stalled.kindTag)
        assertFalse(stalled.isError)
        assertTrue(stalled.isOpen)

        val unknownDto = json.decodeFromString(
            InboxItemDto.serializer(),
            """{"id":"inb-unknown","kind":"future_unknown_kind","status":"open","notify":"info","title":"","createdAt":"2026-12-06T00:00:00Z"}""",
        )
        val unknown = DeskMappers.mapNotification(unknownDto)
        assertEquals(CardState.IDLE, unknown.cardState)
        assertEquals("알림", unknown.kindTag)
        assertEquals("알림", unknown.title)
        assertFalse(unknown.isError)
    }

    @Test
    fun skillScriptApprovalDecodesServerPayloadAndKeepsPlainApprovalUnchanged() {
        val json = Json { ignoreUnknownKeys = true }
        val payloadSha = "d".repeat(64)
        val treeSha = "e".repeat(64)
        val fileSha = "f".repeat(64)
        val scriptDto = json.decodeFromString(
            com.agentflow.mobile.core.network.dto.BotApprovalDto.serializer(),
            """
            {
              "approvalId": "apr-script-1",
              "cardId": "apr:apr-script-1",
              "kind": "approval",
              "botId": "bot-a",
              "botName": "Script Bot",
              "runId": "run-1",
              "actionId": "skill_script:sk-script",
              "actionClass": "write_scoped",
              "descriptor": {
                "tool": "skill_script",
                "actionClass": "write_scoped",
                "target": "Script Skill"
              },
              "reversible": false,
              "tainted": true,
              "payloadSha256": "$payloadSha",
              "policyEpoch": 3,
              "status": "pending",
              "createdAt": 1797077379232,
              "expiresAt": "2026-12-12T12:24:39.232Z",
              "approvedAt": null,
              "consumedAt": null,
              "approvedBy": null,
              "channel": null,
              "source": "bot_approval",
              "isAfItem": false,
              "questionOptions": [],
              "skillScript": {
                "skillId": "sk-script",
                "skillName": "Script Skill",
                "treeSha256": "$treeSha",
                "files": [
                  { "relPath": "scripts/run.sh", "sha256": "$fileSha", "bytes": 7 }
                ],
                "keptUntil": "content_or_policy_change"
              }
            }
            """.trimIndent(),
        )
        val mapped = DeskMappers.mapApproval(scriptDto, null)
        val script = mapped.skillScript!!
        assertEquals("sk-script", script.skillId)
        assertEquals("Script Skill", script.skillName)
        assertEquals(treeSha, script.treeSha256)
        assertEquals("content_or_policy_change", script.keptUntil)
        assertEquals(1, script.files.size)
        assertEquals("scripts/run.sh", script.files[0].relPath)
        assertEquals(fileSha, script.files[0].sha256)
        assertEquals(7L, script.files[0].bytes)
        assertEquals(ActionClass.WRITE_LOCAL, mapped.descriptor.actionClass)

        val card = DeskMappers.mapBoard(null, listOf(mapped), now).single()
        assertEquals("Script Skill", card.title)
        assertEquals("스크립트 스킬", card.kindTag)
        assertFalse(card.title.contains("skill_script"))

        val plain = DeskMappers.mapApproval(scriptDto.copy(skillScript = null), null)
        assertNull(plain.skillScript)
    }

    @Test
    fun mapBoardIncludesOpenApprovalAndPrReviewInboxItemsAndDeduplicates() {
        val inbox = listOf(
            InboxItemDto(
                id = "qa-inbox-approval-1",
                kind = "approval",
                status = "open",
                notify = "needs_you",
                title = "5%에게 먼저 배포할까요?",
                body = "받는 사람 약 1,900명",
                projectId = "workout-app",
                sessionId = "sess-1",
            ),
            InboxItemDto(
                id = "qa-inbox-pr-1",
                kind = "pr_review",
                status = "open",
                notify = "needs_you",
                title = "PR #482를 머지할까요?",
                projectId = "workout-app",
                sessionId = "sess-2",
            ),
            InboxItemDto(
                id = "appr-1",
                kind = "approval",
                status = "open",
                notify = "needs_you",
                title = "중복 승인 항목",
            ),
            InboxItemDto(
                id = "qa-inbox-closed",
                kind = "approval",
                status = "resolved",
                notify = "needs_you",
                title = "이미 처리됨",
            ),
            InboxItemDto(
                id = "qa-inbox-info",
                kind = "info",
                status = "open",
                notify = "silent",
                title = "단순 알림",
            ),
        )

        val cards = DeskMappers.mapBoard(null, listOf(approval), now, ZoneOffset.UTC, inbox = inbox)
        assertEquals(3, cards.size)
        val approvalInbox = cards.first { it.id == "inbox:qa-inbox-approval-1" }
        assertEquals("5%에게 먼저 배포할까요?", approvalInbox.title)
        assertEquals("받는 사람 약 1,900명 · workout-app", approvalInbox.meta)
        assertEquals("approval", approvalInbox.kindTag)
        assertEquals(CardState.NEEDS_YOU, approvalInbox.cardState)
        assertEquals(WaitingKind.HUMAN, approvalInbox.waitingKind)
        assertEquals("sess-1", approvalInbox.sessionId)
        assertNull(approvalInbox.approvalId)

        val prInbox = cards.first { it.id == "inbox:qa-inbox-pr-1" }
        assertEquals("PR #482를 머지할까요?", prInbox.title)
        assertEquals("pr_review", prInbox.kindTag)
        assertEquals(CardState.READY_TO_MERGE, prInbox.cardState)
        assertEquals(WaitingKind.CI, prInbox.waitingKind)
        assertEquals("sess-2", prInbox.sessionId)

        assertEquals(1, BoardProjection.project(cards, BoardFilter.MERGE).attention.size)
        assertEquals(2, BoardProjection.project(cards, BoardFilter.APPROVAL).attention.size)
    }

    @Test
    fun mapBoardDeduplicatesRealServerAfInboxIdsByCardAndRun() {
        val af = AfStateDto(
            projects = listOf(
                AfProjectStateDto(
                    id = "p1",
                    cards = listOf(
                        AfCardDto(key = "card-1", title = "카드 1", run = "run-9", cardState = "NEEDS_YOU"),
                    ),
                    runs = listOf(
                        AfRunDto(run = "run-9", project = "p1", cardState = "NEEDS_YOU"),
                    ),
                ),
            ),
        )
        val inbox = listOf(
            InboxItemDto(
                id = "af:p1:card-1:attach_stalled",
                kind = "attach_stalled",
                status = "open",
                notify = "needs_you",
                title = "중복 연결 멈춤",
                projectId = "p1",
            ),
            InboxItemDto(
                id = "af:p1:card-1:run-9:pr",
                kind = "pr_review",
                status = "open",
                notify = "needs_you",
                title = "중복 PR 알림",
                projectId = "p1",
            ),
            InboxItemDto(
                id = "af:p1:card-1:approval:0",
                kind = "approval",
                status = "open",
                notify = "needs_you",
                title = "중복 승인 알림",
                projectId = "p1",
            ),
            InboxItemDto(
                id = "af:p1:card-2:attach_stalled",
                kind = "attach_stalled",
                status = "open",
                notify = "needs_you",
                title = "다른 카드 멈춤",
                projectId = "p1",
            ),
            InboxItemDto(
                id = "af:p2:card-1:approval",
                kind = "approval",
                status = "open",
                notify = "needs_you",
                title = "다른 프로젝트 승인",
                projectId = "p2",
            ),
        )

        val cards = DeskMappers.mapBoard(af, emptyList(), now, ZoneOffset.UTC, inbox = inbox)
        assertEquals(
            listOf(
                "run:p1:run-9",
                "inbox:af:p1:card-2:attach_stalled",
                "inbox:af:p2:card-1:approval",
            ),
            cards.map { it.id },
        )
    }

    @Test
    fun projectModesCapabilityAndProjectFieldsMapStrictly() {
        assertTrue(
            DeskMappers.isProjectModesAvailable(
                CapabilitiesSnapshotDto(
                    schema = 1,
                    items = mapOf("projects.modes" to CapabilityEntryDto(state = "available")),
                ),
            ),
        )
        assertFalse(
            DeskMappers.isProjectModesAvailable(
                CapabilitiesSnapshotDto(
                    schema = 1,
                    items = mapOf("projects.modes" to CapabilityEntryDto(state = "unavailable")),
                ),
            ),
        )
        assertFalse(
            DeskMappers.isProjectModesAvailable(
                CapabilitiesSnapshotDto(
                    schema = 2,
                    items = mapOf("projects.modes" to CapabilityEntryDto(state = "available")),
                ),
            ),
        )
        assertFalse(DeskMappers.isProjectModesAvailable(null))

        val mapped = DeskMappers.mapRegisteredProjects(
            projects = listOf(
                ProjectDto(id = "p-gen", name = "원고", isGitRepo = false, projectMode = "general"),
                ProjectDto(id = "p-mix", name = "혼합", isGitRepo = true, projectMode = "mixed", codeScopeGlobs = listOf("src/**", " ")),
                ProjectDto(id = "p-unk", name = "구버전", isGitRepo = true, projectMode = "future_mode"),
            ),
            sessions = listOf(
                SessionDto(id = "s-fast", projectId = "p-gen", serviceTier = "FAST"),
                SessionDto(id = "s-std", projectId = "p-gen", serviceTier = "standard"),
            ),
        )
        assertEquals(ProjectMode.GENERAL, mapped[0].projectMode)
        assertTrue(mapped[0].codeScopeGlobs.isEmpty())
        assertEquals("fast", mapped[0].sessions.first { it.sessionId == "s-fast" }.serviceTier)
        assertNull(mapped[0].sessions.first { it.sessionId == "s-std" }.serviceTier)
        assertEquals(ProjectMode.MIXED, mapped[1].projectMode)
        assertEquals(listOf("src/**"), mapped[1].codeScopeGlobs)
        assertNull(mapped[2].projectMode)
    }
}
