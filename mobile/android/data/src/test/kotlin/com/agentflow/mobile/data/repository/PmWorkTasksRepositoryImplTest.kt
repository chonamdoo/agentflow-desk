package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PM_WORK_TASKS_CAPABILITY_ID
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.PmWorkTasksException
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.SubagentWaitingKind
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WORK_TASK_SESSION_PURPOSE
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskCompletion
import com.agentflow.mobile.core.model.WorkTaskContentFormat
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskRequestContent
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryChannel
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryStatus
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.WorkTaskTeamState
import com.agentflow.mobile.core.model.WorkTaskUnblockTarget
import com.agentflow.mobile.core.model.resolveScopedSkillEvidence
import com.agentflow.mobile.core.model.sanitizeWorkTaskEvidenceText
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.api.PmWorkTasksApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionForkedFromDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.PmWorkTasksMapper
import com.agentflow.mobile.data.mapper.SessionDerivedActionMapper
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.File
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.Interceptor
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PmWorkTasksRepositoryImplTest {
    private val json = Json { ignoreUnknownKeys = true }

    private fun loadFixture(): JsonObject {
        val candidates = listOf(
            File("../../../design/fixtures/pm-work-tasks/responses.json"),
            File("design/fixtures/pm-work-tasks/responses.json"),
            File("../../design/fixtures/pm-work-tasks/responses.json"),
        )
        val file = candidates.firstOrNull { it.isFile }
            ?: error("Fixture not found: pm-work-tasks/responses.json (cwd=${File(".").absolutePath})")
        return json.parseToJsonElement(file.readText()).jsonObject
    }

    private class FakeHostRepo(
        baseUrl: String,
        scope: String,
        id: String = "host-4710",
        pairedAtEpochMs: Long = 100L,
    ) : HostConnectionRepository {
        val host = HostProfile(
            id = id,
            displayName = "Host $id",
            baseUrl = baseUrl,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-$id",
            scope = scope,
            isActive = true,
            pairedAtEpochMs = pairedAtEpochMs,
        )
        override val profiles = MutableStateFlow(listOf(host))
        override val activeProfile = MutableStateFlow<HostProfile?>(host)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = host
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(host)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok-4710"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private data class RepoHarness(
        val repo: PmWorkTasksRepositoryImpl,
        val hosts: FakeHostRepo,
        val registry: ActiveHostRegistry,
        val sessionExpiry: SessionExpiry,
    )

    private fun buildHarness(
        server: MockWebServer,
        scope: String = MobileScope.MOBILE_STANDARD.wire,
        extraInterceptor: Interceptor? = null,
    ): RepoHarness {
        val baseUrl = server.url("/").toString().trimEnd('/')
        val hosts = FakeHostRepo(baseUrl = baseUrl, scope = scope)
        val registry = ActiveHostRegistry().apply {
            update(baseUrl, "tok-4710", hosts.host.id, hosts.host.pairedAtEpochMs)
        }
        val sessionExpiry = SessionExpiry()
        val okHttpBuilder = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)).newBuilder()
        if (extraInterceptor != null) {
            okHttpBuilder.addInterceptor(extraInterceptor)
        }
        val retrofit = NetworkModule.provideRetrofit(okHttpBuilder.build(), NetworkModule.provideJson())
        val api: PmWorkTasksApi = NetworkModule.providePmWorkTasksApi(retrofit)
        val botParityApi: BotParityApi = NetworkModule.provideBotParityApi(retrofit)
        val repo = PmWorkTasksRepositoryImpl(hosts, api, botParityApi, registry, sessionExpiry)
        return RepoHarness(repo, hosts, registry, sessionExpiry)
    }

    @Test
    fun sharedFixtureListDetailsAndEventParseAccurately() = runTest {
        val fixture = loadFixture()
        val listJson = fixture.getValue("list").jsonObject
        val detailsJson = fixture.getValue("details").jsonObject
        val eventJson = fixture.getValue("event").jsonObject

        val event = DeskRealtimeEventParser.parseFrame(eventJson.toString(), fallbackNowMs = 500L)
            .single() as DeskRealtimeEvent.WorkTasksUpdated
        assertEquals("updated", event.action)
        assertEquals("project-1", event.projectId)
        assertEquals("session-pm", event.sessionId)
        assertEquals("0123456789abcdef", event.revision)
        assertEquals("2026-12-23T05:00:00.000000+00:00", event.at)

        val server = MockWebServer()
        server.start()
        try {
            val harness = buildHarness(server)
            server.enqueue(MockResponse().setResponseCode(200).setBody(listJson.toString()))
            val listed = harness.repo.listWorkTasks("session-pm").getOrThrow()
            assertEquals("desk-work-tasks/1", listed.schema)
            assertEquals("session-pm", listed.sessionId)
            assertEquals("project-1", listed.projectId)
            assertEquals("0123456789abcdef", listed.revision)
            assertEquals(0, listed.pm.answerCount)
            assertNull(listed.pm.latestAnswerAt)
            assertEquals(1, listed.pm.children?.running)
            assertEquals(1, listed.pm.children?.done)
            assertEquals(WorkTaskTeamState.RUNNING, listed.pm.team?.state)
            assertEquals(1_000_000L, listed.pm.team?.limitTokens)
            assertFalse(listed.pm.team?.usageComplete == true)
            assertTrue(listed.pm.team?.formatUsageLabelKo()?.startsWith("약 ") == true)
            assertTrue(listed.pm.hasTeamInfo)
            assertEquals(6, listed.tasks.size)
            val surveyTask = listed.tasks.first { it.ref == "survey" }
            assertEquals(1, surveyTask.children?.running)
            assertEquals(1, surveyTask.children?.waiting)
            assertEquals(1, surveyTask.children?.blocked)
            assertEquals(1, surveyTask.children?.done)
            assertEquals(1, surveyTask.children?.failed)
            assertEquals(1, surveyTask.children?.cancelled)
            assertEquals(1, surveyTask.children?.unconfirmed)
            assertEquals(WorkTaskTeamState.RUNNING, surveyTask.team?.state)
            val page = listed.tasks.first { it.ref == "page" }
            assertEquals(WorkTaskStatus.WAITING, page.status)
            assertEquals("dependency", page.reason)
            assertEquals(listOf("poster", "copy"), page.waitingFor.map { it.ref })
            assertEquals(WorkTaskCompletion.CHECKS, page.completion)
            assertNull(page.changedFiles)

            val expectedKeys = listOf(
                "choiceOpen",
                "choiceDone",
                "approvalOpen",
                "approvalDone",
                "questionOpen",
                "sendOpen",
                "sendDone",
                "sendCheckOpen",
                "sendCheckDone",
                "retriedDone",
            )
            for (key in expectedKeys) {
                server.enqueue(
                    MockResponse().setResponseCode(200).setBody(detailsJson.getValue(key).toString()),
                )
            }

            val choiceOpen = harness.repo.getWorkTask("session-pm", "slice-poster").getOrThrow()
            val choiceContent = choiceOpen.request!!.content as WorkTaskRequestContent.Choice
            assertEquals("두 가지 색으로 그렸어요", choiceContent.summary)
            assertEquals(WorkTaskContentFormat.SVG, choiceContent.options[0].format)
            assertEquals(WorkTaskContentFormat.HTML, choiceContent.options[1].format)

            val choiceDone = harness.repo.getWorkTask("session-pm", "slice-poster").getOrThrow()
            assertNull(choiceDone.request)
            assertEquals("option-2", choiceDone.result!!.choice!!.id)
            assertEquals("차가운 색", choiceDone.result!!.choice!!.title)

            val approvalOpen = harness.repo.getWorkTask("session-pm", "slice-copy").getOrThrow()
            val approvalContent = approvalOpen.request!!.content as WorkTaskRequestContent.Approval
            assertEquals(WorkTaskContentFormat.MARKDOWN, approvalContent.format)
            assertEquals("**내일** 신청하세요", approvalContent.content)

            val approvalDone = harness.repo.getWorkTask("session-pm", "slice-copy").getOrThrow()
            assertEquals(WorkTaskStatus.DONE, approvalDone.task.status)
            assertNotNull(approvalDone.result)
            assertNull(approvalDone.result!!.choice)

            val questionOpen = harness.repo.getWorkTask("session-pm", "slice-survey").getOrThrow()
            val questionContent = questionOpen.request!!.content as WorkTaskRequestContent.Question
            assertEquals("두 곳의 자료가 있어요", questionContent.context)
            assertEquals(listOf("서울", "부산"), questionOpen.request!!.options.map { it.title })
            assertEquals(8, questionOpen.childItems.size)
            assertTrue(questionOpen.childItems.first { it.id == "mate-lead" }.isWatcherRole)
            assertEquals(17_959L, questionOpen.childItems.first { it.id == "mate-price" }.totalTokens)
            assertEquals(SubagentWaitingKind.APPROVAL, questionOpen.childItems.first { it.id == "mate-visit" }.waiting)
            assertEquals(SubagentWaitingKind.USAGE_LIMIT, questionOpen.childItems.first { it.id == "mate-photo" }.waiting)
            assertTrue(questionOpen.childItems.first { it.id == "mate-forum" }.unconfirmed)

            val sendOpen = harness.repo.getWorkTask("session-pm", "slice-mail").getOrThrow()
            assertEquals(WorkTaskRequestType.SEND, sendOpen.request!!.type)
            val sendContent = sendOpen.request!!.content as WorkTaskRequestContent.Send
            assertEquals("gmail", sendContent.kind)
            assertEquals("홍보 메일", sendContent.accountLabel)
            assertEquals(listOf("press@example.com", "partner@example.com"), sendContent.recipients)
            assertEquals("신청 안내", sendContent.subject)
            assertEquals("내일 10시에 신청을 엽니다.", sendContent.body)
            assertEquals("thread-1", sendContent.threadId)

            val sendDone = harness.repo.getWorkTask("session-pm", "slice-mail").getOrThrow()
            assertEquals(WorkTaskRequestType.SEND, sendDone.result!!.type)
            assertTrue(sendDone.result!!.content is WorkTaskRequestContent.Send)

            val sendCheckOpen = harness.repo.getWorkTask("session-pm", "slice-notice").getOrThrow()
            assertEquals(WorkTaskRequestType.SEND_CHECK, sendCheckOpen.request!!.type)
            assertEquals(listOf("sent", "not_sent"), sendCheckOpen.request!!.options.map { it.id })
            val sendCheckContent = sendCheckOpen.request!!.content as WorkTaskRequestContent.Send
            assertEquals(listOf("#launch"), sendCheckContent.recipients)
            assertNull(sendCheckContent.subject)

            val sendCheckDone = harness.repo.getWorkTask("session-pm", "slice-notice").getOrThrow()
            assertEquals(WorkTaskRequestType.SEND_CHECK, sendCheckDone.result!!.type)

            val retriedDone = harness.repo.getWorkTask("session-pm", "slice-copy-3").getOrThrow()
            assertEquals(2, retriedDone.attempts.size)
            assertEquals(1, retriedDone.attempts[0].attempt)
            assertEquals("session-copy-1", retriedDone.attempts[0].sessionId)
            assertEquals(WorkTaskStatus.FAILED, retriedDone.attempts[0].status)
            assertNull(retriedDone.attempts[1].sessionId)

            assertEquals(WorkTaskUnblockTarget.PROJECT_PERMISSION, WorkTaskUnblockTarget.fromWire("project_permission"))
            assertEquals(WorkTaskUnblockTarget.PERMISSION_LIMITS, WorkTaskUnblockTarget.fromWire("permission_limits"))
            assertEquals(WorkTaskUnblockTarget.INBOX, WorkTaskUnblockTarget.fromWire("inbox"))
            assertNull(WorkTaskUnblockTarget.fromWire("unknown_target"))
            val blockedPerm = WorkTaskItem(
                id = "b1",
                ref = "dev",
                batchId = "plan",
                kind = "dev",
                title = "권한 막힘",
                status = WorkTaskStatus.NEEDS_REVIEW,
                rawStatus = "needs_review",
                reason = "worker_permission",
                unblock = WorkTaskUnblockTarget.PROJECT_PERMISSION,
            )
            assertEquals("막힘", blockedPerm.displayStatusLabelKo)
            assertEquals(StatusTone.NEEDS, blockedPerm.displayStatusTone)
            val unknownReasonTask = blockedPerm.copy(status = WorkTaskStatus.RUNNING, rawStatus = "running", reason = "future_reason")
            assertEquals("확인 필요", unknownReasonTask.displayStatusLabelKo)

            val rawSkillEvidence = json.parseToJsonElement(
                """{"schema":1,"status":"delivered","reason":null,"attempt":1,"turnId":"t-1","provider":"provider-a","skillTransport":"stdio","resumed":false,"compacted":false,"promptDispatched":true,"inlineBodiesSent":false,"promptTruncated":false,"catalogAttached":true,"catalogUnobservable":false,"eventsTruncated":false,"revoked":false,"revokedWithPendingReads":false,"snapshotSha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","projectApprovalVersion":2,"workerReadConfirmed":false,"workerReadStatus":"unobservable","counts":{"listAllowedCount":1,"listDeniedCount":0,"bodyReadAllowedCount":1,"bodyReadDeniedCount":0,"bodyDeliveredAllowedCount":1,"bodyDeliveredDeniedCount":0,"refReadAllowedCount":0,"refReadDeniedCount":0,"refDeliveredAllowedCount":0,"refDeliveredDeniedCount":0,"otherReadDeniedCount":0,"otherDeliveredDeniedCount":0,"unmatchedDeliveryCount":0,"pendingReadCount":0},"skills":[{"skillId":"pdf-guide","status":"delivered","bodyStatus":"delivered","referenceStatus":null,"source":"project_approved","version":"1.2.0","approvalVersion":2,"bodyBytes":512,"bodySha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","referenceBytes":null,"reason":null,"deliveryChannel":"mcp","hostRead":true,"bodyDeliveredToWorker":true,"workerReadConfirmed":false,"workerReadStatus":"unobservable","missing":false,"truncated":false,"unobservable":false},{"skillId":"listed-only","status":"listed","bodyStatus":"listed","referenceStatus":null,"source":"local_project","version":"1.0.0","approvalVersion":1,"bodyBytes":100,"bodySha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","referenceBytes":50,"reason":null,"deliveryChannel":"mcp","hostRead":false,"bodyDeliveredToWorker":false,"workerReadConfirmed":false,"workerReadStatus":"unobservable","missing":false,"truncated":false,"unobservable":false}]}""",
            )
            val parsedEvidence = PmWorkTasksMapper.parseSkillEvidence(rawSkillEvidence)
            assertNotNull(parsedEvidence)
            assertEquals(WorkTaskSkillDeliveryStatus.DELIVERED, parsedEvidence!!.status)
            assertFalse(parsedEvidence.workerReadConfirmed)
            assertEquals("unobservable", parsedEvidence.workerReadStatus)
            assertEquals(2, parsedEvidence.skills.size)
            assertEquals(WorkTaskSkillDeliveryChannel.MCP, parsedEvidence.skills[0].deliveryChannel)
            assertEquals("project_approved", parsedEvidence.skills[0].source)
            assertEquals(512, parsedEvidence.skills[0].bodyBytes)
            assertNull(parsedEvidence.skills[1].source)
            assertNull(parsedEvidence.skills[1].bodyBytes)
            assertNull(parsedEvidence.skills[1].referenceBytes)
            assertNotNull(
                resolveScopedSkillEvidence(
                    evidence = parsedEvidence,
                    expectedAttempt = 1,
                    expectedSessionId = "session-copy",
                    completion = WorkTaskCompletion.HUMAN_APPROVAL,
                    scopeMatches = true,
                    connectionStale = false,
                ),
            )
            assertNull(
                resolveScopedSkillEvidence(
                    evidence = parsedEvidence,
                    expectedAttempt = 2,
                    expectedSessionId = "session-copy",
                    completion = WorkTaskCompletion.HUMAN_APPROVAL,
                    scopeMatches = true,
                    connectionStale = false,
                ),
            )
            assertNull(
                resolveScopedSkillEvidence(
                    evidence = parsedEvidence,
                    expectedAttempt = 1,
                    expectedSessionId = "session-copy",
                    completion = WorkTaskCompletion.CHECKS,
                    scopeMatches = true,
                    connectionStale = false,
                ),
            )
            val sanitized = sanitizeWorkTaskEvidenceText("파일 /Users/alice/secret.txt 및 bob@example.com")
            assertFalse(sanitized.contains("/Users/alice"))
            assertFalse(sanitized.contains("bob@example.com"))

            val noticeAndSubagentDetail = DeskMappers.mapSessionDetail(
                SessionDetailResponseDto(
                    session = SessionDto(id = "session-notice-check", projectId = "proj-1", role = "agent"),
                    items = listOf(
                        SessionItemDto(
                            sessionId = "session-notice-check",
                            turnId = "turn-1",
                            position = 0,
                            item = json.parseToJsonElement(
                                """{"kind":"notice","id":"n-1","level":"warning","code":"team_result_missing","message":"팀 결과가 빠졌을 수 있어요."}""",
                            ),
                        ),
                        SessionItemDto(
                            sessionId = "session-notice-check",
                            turnId = "turn-1",
                            position = 1,
                            item = json.parseToJsonElement(
                                """{"kind":"subagent","id":"sub-1","childThreadId":"th-1","status":"in_progress","description":"가격 조사","model":"sonnet","waiting":"approval","unconfirmed":true}""",
                            ),
                        ),
                    ),
                ),
                "session-notice-check",
            )
            val noticeMsg = noticeAndSubagentDetail.messages.single()
            assertEquals(BotChatRole.SYSTEM, noticeMsg.role)
            assertEquals("team_result_missing", noticeMsg.noticeCode)
            assertEquals("warning", noticeMsg.noticeLevel)
            assertEquals("팀 결과가 빠졌을 수 있어요.", noticeMsg.content)
            val subagent = noticeAndSubagentDetail.subagents.single()
            assertEquals("sonnet", subagent.model)
            assertEquals(SubagentWaitingKind.APPROVAL, subagent.waiting)
            assertTrue(subagent.unconfirmed)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun capabilityCompatibilityWorkTaskFilteringAndInboxMapping() {
        val fixture = loadFixture()
        assertFalse(PmWorkTasksMapper.isAvailable(null))
        assertFalse(PmWorkTasksMapper.isAvailable(CapabilitiesSnapshotDto(schema = 0)))
        assertFalse(
            PmWorkTasksMapper.isAvailable(
                CapabilitiesSnapshotDto(
                    schema = 1,
                    items = mapOf(PM_WORK_TASKS_CAPABILITY_ID to CapabilityEntryDto(state = "unavailable")),
                ),
            ),
        )
        assertTrue(
            PmWorkTasksMapper.isAvailable(
                CapabilitiesSnapshotDto(
                    schema = 1,
                    items = mapOf(PM_WORK_TASKS_CAPABILITY_ID to CapabilityEntryDto(state = "available")),
                ),
            ),
        )

        assertEquals(WorkTaskStatus.UNKNOWN, WorkTaskStatus.fromWire("future_state"))
        assertEquals("확인 필요", WorkTaskStatus.UNKNOWN.labelKo)

        val pmSession = SessionDto(id = "session-pm", projectId = "proj-1", role = "pm", title = "PM")
        val workChild = SessionDto(
            id = "session-child",
            projectId = "proj-1",
            role = "agent",
            purpose = WORK_TASK_SESSION_PURPOSE,
            parentSessionId = "session-pm",
            title = "포스터 시안",
        )
        val projectlessWorkChild = SessionDto(
            id = "session-child-2",
            projectId = null,
            role = "agent",
            purpose = WORK_TASK_SESSION_PURPOSE,
            parentSessionId = "session-pm",
            sessionMode = "everyday",
        )
        val sideChat = SessionDto(
            id = "session-side",
            projectId = "proj-1",
            forkedFrom = SessionForkedFromDto(sessionId = "session-pm", kind = "side_chat"),
        )
        val projects = DeskMappers.mapRegisteredProjects(
            projects = listOf(ProjectDto(id = "proj-1", name = "Alpha", path = "/tmp/alpha")),
            sessions = listOf(pmSession, workChild, sideChat),
        )
        assertEquals(listOf("session-pm", "session-side"), projects.single().sessions.map { it.sessionId })
        assertTrue(DeskMappers.mapProjectlessSessions(listOf(projectlessWorkChild)).isEmpty())
        assertTrue(SessionDerivedActionMapper.mapEverydaySessions(listOf(projectlessWorkChild)).isEmpty())
        assertTrue("session-child" in DeskMappers.mapKnownSessionIds(listOf(pmSession, workChild)))

        val childDetail = DeskMappers.mapSessionDetail(SessionDetailResponseDto(session = workChild), "session-child")
        assertTrue(childDetail.session.isWorkTask)
        assertEquals("session-pm", childDetail.session.parentSessionId)
        assertNull(childDetail.workTasks)

        val pmDetail = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = pmSession,
                workTasks = fixture.getValue("list").jsonObject,
            ),
            "session-pm",
        )
        assertNotNull(pmDetail.workTasks)
        assertEquals(6, pmDetail.workTasks!!.tasks.size)

        val workInbox = DeskMappers.mapNotification(
            InboxItemDto(
                id = "wreq-poster",
                kind = "question",
                status = "open",
                title = "시안을 골라 주세요",
                projectId = "proj-1",
                sessionId = "session-poster",
                requestId = "wreq-poster",
            ),
        )
        assertTrue(workInbox.isWorkTaskRequest)
        assertEquals("proj-1", workInbox.projectId)
        assertEquals("wreq-poster", workInbox.requestId)
        val normalInbox = DeskMappers.mapNotification(
            InboxItemDto(id = "inbox-1", kind = "approval", status = "open", title = "일반 승인"),
        )
        assertFalse(normalInbox.isWorkTaskRequest)
    }

    @Test
    fun ensureProjectPmPauseResumeAndErrorsRespectScopeAndReadOnly() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val readonly = buildHarness(server, scope = MobileScope.MOBILE_READONLY.wire)
            val ensureDenied = readonly.repo.ensureProjectPm("proj-1").exceptionOrNull() as PmWorkTasksException
            assertEquals(403, ensureDenied.httpStatus)
            assertEquals("readonly_forbidden", ensureDenied.errorCode)
            val pauseDenied = readonly.repo.pauseWorkTask("session-pm", "slice-1").exceptionOrNull() as PmWorkTasksException
            assertEquals(403, pauseDenied.httpStatus)
            val resumeDenied = readonly.repo.resumeWorkTask("session-pm", "slice-1").exceptionOrNull() as PmWorkTasksException
            assertEquals(403, resumeDenied.httpStatus)
            val answerDenied = readonly.repo.answerWorkRequest("session-1", "wreq-1", WorkTaskAnswer.Approve)
                .exceptionOrNull() as PmWorkTasksException
            assertEquals(403, answerDenied.httpStatus)
            val continueDenied = readonly.repo.continuePmTeam("session-pm")
                .exceptionOrNull() as PmWorkTasksException
            assertEquals(403, continueDenied.httpStatus)
            assertEquals("readonly_forbidden", continueDenied.errorCode)
            assertEquals(0, server.requestCount)

            val harness = buildHarness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"session":{"id":"session-pm","projectId":"proj-1","role":"pm","status":"idle"},"seq":0}""",
                ),
            )
            val reused = harness.repo.ensureProjectPm("proj-1").getOrThrow()
            assertEquals("session-pm", reused.session.sessionId)
            assertEquals(0L, reused.seq)
            assertFalse(reused.created)
            val req1 = server.takeRequest()
            assertEquals("POST", req1.method)
            assertEquals("/api/orchestration/projects/proj-1/pm", req1.path)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"session":{"id":"session-pm-2","projectId":"proj-1","role":"pm","status":"idle"},"seq":7}""",
                ),
            )
            val created = harness.repo.ensureProjectPm("proj-1").getOrThrow()
            assertTrue(created.created)
            assertEquals(7L, created.seq)
            server.takeRequest()

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"task":{"id":"slice-copy","ref":"copy","batchId":"plan","kind":"ad","title":"광고 문구","status":"paused","reason":"user","completion":"human_approval","canPause":false,"canResume":true}}""",
                ),
            )
            val paused = harness.repo.pauseWorkTask("session-pm", "slice-copy").getOrThrow()
            assertEquals(WorkTaskStatus.PAUSED, paused.status)
            assertTrue(paused.canResume)
            val pauseReq = server.takeRequest()
            assertEquals("POST", pauseReq.method)
            assertEquals("/api/sessions/session-pm/work-tasks/slice-copy/pause", pauseReq.path)

            server.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"work_session_archived","message":"archived"}}""",
                ),
            )
            val archivedErr = harness.repo.resumeWorkTask("session-pm", "slice-copy").exceptionOrNull() as PmWorkTasksException
            assertTrue(archivedErr.isConflict)
            assertEquals("work_session_archived", archivedErr.errorCode)
            val resumeReq = server.takeRequest()
            assertEquals("/api/sessions/session-pm/work-tasks/slice-copy/resume", resumeReq.path)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"sessionId":"session-pm","turnId":"turn-rec-1","alreadyQueued":false}""",
                ),
            )
            val continued = harness.repo.continuePmTeam("session-pm").getOrThrow()
            assertEquals("session-pm", continued.sessionId)
            assertEquals("turn-rec-1", continued.turnId)
            assertFalse(continued.alreadyQueued)
            val continueReq = server.takeRequest()
            assertEquals("POST", continueReq.method)
            assertEquals("/api/sessions/session-pm/resume-recovery", continueReq.path)

            server.enqueue(
                MockResponse().setResponseCode(503).setBody(
                    """{"error":{"code":"capability_unavailable","message":"disabled"}}""",
                ),
            )
            val disabledErr = harness.repo.listWorkTasks("session-pm").exceptionOrNull() as PmWorkTasksException
            assertTrue(disabledErr.isCapabilityUnavailable)
            assertEquals("capability_unavailable", disabledErr.errorCode)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun answerWorkRequestEncodesSelectionApprovalAndSendCheckPayloads() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val harness = buildHarness(server)
            val badPrefix = harness.repo.answerWorkRequest("s1", "req-1", WorkTaskAnswer.Approve)
                .exceptionOrNull() as PmWorkTasksException
            assertEquals(400, badPrefix.httpStatus)
            assertEquals(0, server.requestCount)

            val cases = listOf(
                Triple("wreq-poster", WorkTaskAnswer.SelectChoice("option-2"), """{"kind":"answer","answers":{"choice":["option-2"]}}"""),
                Triple("wreq-poster", WorkTaskAnswer.RequestChoiceRevision("더 밝게"), """{"kind":"answer","answers":{"feedback":["더 밝게"]}}"""),
                Triple("wreq-survey", WorkTaskAnswer.AnswerQuestion("서울"), """{"kind":"answer","answers":{"answer":["서울"]}}"""),
                Triple("wreq-mail", WorkTaskAnswer.Approve, """{"kind":"approval","decision":"allow_once"}"""),
                Triple("wreq-copy", WorkTaskAnswer.Deny("문구 수정"), """{"kind":"approval","decision":"deny","message":"문구 수정"}"""),
                Triple("wreq-notice-check", WorkTaskAnswer.ConfirmSendCheck(true), """{"kind":"answer","answers":{"choice":["sent"]}}"""),
                Triple("wreq-notice-check", WorkTaskAnswer.ConfirmSendCheck(false), """{"kind":"answer","answers":{"choice":["not_sent"]}}"""),
            )
            for ((reqId, answer, expectedResponse) in cases) {
                server.enqueue(
                    MockResponse().setResponseCode(200).setBody(
                        """{"ok":true,"requestId":"$reqId","idempotentReplay":true}""",
                    ),
                )
                val receipt = harness.repo.answerWorkRequest("session-work", reqId, answer).getOrThrow()
                assertEquals(reqId, receipt.requestId)
                assertTrue(receipt.idempotentReplay)
                val recorded = server.takeRequest()
                assertEquals("POST", recorded.method)
                assertEquals("/api/sessions/session-work/respond", recorded.path)
                val body = json.parseToJsonElement(recorded.body.readUtf8()).jsonObject
                assertEquals(reqId, body.getValue("requestId").jsonPrimitive.content)
                assertEquals(json.parseToJsonElement(expectedResponse), body.getValue("response"))
            }

            server.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"request_already_settled","message":"settled"}}""",
                ),
            )
            val settled = harness.repo.answerWorkRequest("session-work", "wreq-mail", WorkTaskAnswer.Approve)
                .exceptionOrNull() as PmWorkTasksException
            assertTrue(settled.isConflict)
            assertTrue(settled.needsRefresh)
            assertEquals("request_already_settled", settled.errorCode)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun hostSwitchMidFlightDoesNotExpireNewHostOnStale401() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            lateinit var harness: RepoHarness
            val switchInterceptor = Interceptor { chain ->
                val switched = harness.hosts.host.copy(id = "host-new", pairedAtEpochMs = 200L)
                harness.hosts.activeProfile.value = switched
                harness.registry.update(switched.baseUrl, "tok-new", switched.id, switched.pairedAtEpochMs)
                chain.proceed(chain.request())
            }
            harness = buildHarness(server, extraInterceptor = switchInterceptor)
            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))

            val err = harness.repo.listWorkTasks("session-pm").exceptionOrNull()
            assertTrue(err is IOException)
            assertFalse(harness.sessionExpiry.isExpired(harness.hosts.activeProfile.value!!))
            assertTrue(harness.hosts.activeProfile.value!!.id == "host-new")
        } finally {
            server.shutdown()
        }
    }
}
