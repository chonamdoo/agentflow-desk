package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.WORK_TASKS_NOT_STOPPED_KO
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.CommandEvent
import com.agentflow.mobile.domain.repository.GitChange
import com.agentflow.mobile.domain.repository.OpenTasksChoice
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.TasksNotStoppedException
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import java.io.IOException
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class WorkspaceRecordsTest {
    @get:Rule val folder = TemporaryFolder()
    private val hosts = FakeHostRepository()
    private val host = requireNotNull(hosts.activeProfile.value).copy(pairedAtEpochMs = 10L)
    private val notes by lazy { WorkspaceNotes(folder.root, { it.reversed() }, { it.reversed() }) }

    @Test
    fun noteIdentityIncludesPairingScopeServerEnvironmentAndProject() = runBlocking {
        val key = noteSlot(host, "atlas")
        notes.access(key, "draft", "") {}
        listOf(
            host.copy(pairedAtEpochMs = 11L), host.copy(id = "other"), host.copy(baseUrl = "https://other"),
            host.copy(environmentId = "dev"), host.copy(scope = "mobile:readonly"),
        ).forEach { assertEquals("", notes.access(noteSlot(it, "atlas"), null, null) {}) }
        assertEquals("", notes.access(noteSlot(host, "other"), null, null) {})
        assertEquals("draft", notes.access(noteSlot(host.copy(displayName = "renamed"), "atlas"), null, null) {})
    }

    @Test
    fun staleEditorAndDisconnectDuringSaveLeaveOriginalIntact() = runBlocking {
        val slot = noteSlot(host, "atlas")
        notes.access(slot, "first", "") {}
        assertTrue(runCatching { notes.access(slot, "lost", "") {} }.exceptionOrNull() is IOException)
        var checks = 0
        val result = runCatching { notes.access(slot, "late", "first") { if (++checks == 2) throw IOException() } }
        assertTrue(result.isFailure)
        assertEquals("first", notes.access(slot, null, null) {})
        assertEquals(1, folder.root.listFiles()?.size)
    }

    private fun reopened() = WorkspaceNotes(folder.root, { it.reversed() }, { it.reversed() })

    @Test
    fun aMemoSurvivesARestartAndAnErasedMemoStaysEmpty() = runBlocking {
        val slot = noteSlot(host, "atlas")
        notes.access(slot, "draft", "") {}
        assertEquals("draft", reopened().access(slot, null, null) {})

        reopened().access(slot, "", "draft") {}
        assertTrue(runCatching { notes.access(slot, "late", "draft") {} }.exceptionOrNull() is IOException)
        assertEquals("", reopened().access(slot, null, null) {})
    }

    @Test
    fun anUnreadableMemoIsReportedAndNeverOverwritten() = runBlocking {
        val slot = noteSlot(host, "atlas")
        notes.access(slot, "draft", "") {}
        val file = folder.root.resolve(slot)
        file.writeText("damaged")

        assertTrue(runCatching { notes.access(slot, null, null) {} }.exceptionOrNull() is IOException)
        listOf("new", "").forEach { text ->
            assertTrue(runCatching { notes.access(slot, text, "") {} }.exceptionOrNull() is IOException)
        }
        assertEquals("damaged", file.readText())
    }

    @Test
    fun aViewOnlyPhoneWritesOnlyItsOwnMemoAndSendsNothing() = runBlocking {
        MockWebServer().use { server ->
            val viewer = host.copy(baseUrl = server.url("/").toString().trimEnd('/'), scope = "mobile:readonly")
            hosts.activeProfile.value = viewer
            val registry = ActiveHostRegistry().apply { update(viewer.baseUrl, null, viewer.id, viewer.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val workspace = WorkspaceRepository(hosts, registry, api, SessionExpiry()) { notes }

            assertEquals(ProjectRecord.Note("x"), workspace.record(viewer, "p", ProjectQuery.Note("x", "")).getOrThrow())
            assertEquals(ProjectRecord.Note(""), workspace.record(viewer, "p", ProjectQuery.Note("", "x")).getOrThrow())
            listOf(
                WorkspaceEdit.Pin("p", true),
                WorkspaceEdit.Name("p", "새 이름"),
                WorkspaceEdit.Vision("p", "목표"),
                WorkspaceEdit.Rename("s", "새 제목"),
                WorkspaceEdit.Archive("s", false),
            ).forEach { change -> assertTrue(workspace.edit(viewer, change).isFailure) }
            assertEquals(0, server.requestCount)
        }
    }

    @Test
    fun onlyTheSelectedSessionCanSupplyGitAndCommandEvents() = runBlocking {
        MockWebServer().use { server ->
            val current = host.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = current
            val registry = ActiveHostRegistry().apply { update(current.baseUrl, null, current.id, current.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val workspace = WorkspaceRepository(hosts, registry, api, SessionExpiry()) { notes }
            val git = ProjectQuery.Session("s", true)
            server.enqueue(MockResponse().setBody("""{"session":{"id":"s","projectId":"other"}}"""))
            assertTrue(workspace.record(current, "p", git).isFailure)
            assertEquals(1, server.requestCount)
            assertEquals("/api/sessions/s", server.takeRequest().path)
            val session = """{"id":"s","projectId":"p"}"""
            server.enqueue(MockResponse().setBody("""{"session":$session}"""))
            server.enqueue(MockResponse().setBody("""{"branch":"main","ahead":1,"behind":2,"files":[{"status":"??","path":"demo.txt"}],"truncated":true}"""))
            val result = workspace.record(current, "p", git).getOrThrow()
            assertEquals(ProjectRecord.Git("main", 1, 2, listOf(GitChange("??", "demo.txt")), true), result)
            assertEquals("/api/sessions/s", server.takeRequest().path)
            assertEquals("/api/sessions/s/git/status", server.takeRequest().path)
            server.enqueue(MockResponse().setBody("""{"session":$session,"items":[
              {"sessionId":"s","item":{"kind":"tool_call","toolKind":"command","command":"private","exitCode":0}},
              {"sessionId":"other","item":{"type":"command_execution","exit_code":42}},
              {"sessionId":"s","item":{"kind":"tool_call","toolKind":"read","exitCode":1}},
              {"sessionId":"s","item":{"type":"command_execution","exit_code":2}}]}"""))
            val commands = workspace.record(current, "p", git.copy(git = false)).getOrThrow()
            assertEquals(ProjectRecord.Commands(listOf(CommandEvent(null, 2), CommandEvent(null, 0))), commands)
            assertFalse(commands.toString().contains("private"))
            val viewer = current.copy(scope = "mobile:readonly")
            hosts.activeProfile.value = viewer
            assertEquals(ProjectRecord.Note("x"), workspace.record(viewer, "p", ProjectQuery.Note("x", "")).getOrThrow())
            registry.update(current.baseUrl, null, current.id, current.pairedAtEpochMs + 1)
            assertTrue(workspace.record(viewer, "p", git).isFailure)
            assertEquals(4, server.requestCount)
        }
    }

    @Test
    fun archivingSendsStopOnlyWhenChosenAndReportsTasksThatWouldNotStop() = runBlocking {
        MockWebServer().use { server ->
            val current = host.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = current
            val registry = ActiveHostRegistry().apply { update(current.baseUrl, null, current.id, current.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val workspace = WorkspaceRepository(hosts, registry, api, SessionExpiry()) { notes }
            suspend fun refusal(body: String, choice: OpenTasksChoice? = null): Throwable? {
                server.enqueue(MockResponse().setResponseCode(409).setBody(body))
                return workspace.edit(current, WorkspaceEdit.Archive("s", false, choice)).exceptionOrNull()
            }
            fun conflict(code: String, extra: String = "") = """{"error":{"code":"$code","message":"no"}$extra}"""
            val twoLeft = conflict("work_tasks_not_stopped", ""","openCount":2""")
            val left = refusal(twoLeft, OpenTasksChoice.STOP) as TasksNotStoppedException
            assertEquals(2, left.openCount)
            assertEquals("""{"workTasks":"stop"}""", server.takeRequest().body.readUtf8())
            refusal(twoLeft, OpenTasksChoice.KEEP)
            assertEquals("{}", server.takeRequest().body.readUtf8())
            refusal(twoLeft)
            assertEquals("{}", server.takeRequest().body.readUtf8())
            assertEquals(WORK_TASKS_NOT_STOPPED_KO, refusal(conflict("work_tasks_not_stopped"))?.message)
            assertEquals("항목이 바뀌었습니다. 목록을 새로 고치세요.", refusal(conflict("turn_running"))?.message)
            assertEquals("항목이 바뀌었습니다. 목록을 새로 고치세요.", refusal("<html>")?.message)
        }
    }

    @Test
    fun flowRunsRequestsDelegationProgressAndDecodesLegacyAndNewResponses() = runBlocking {
        MockWebServer().use { server ->
            val current = host.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = current
            val registry = ActiveHostRegistry().apply { update(current.baseUrl, null, current.id, current.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val workspace = WorkspaceRepository(hosts, registry, api, SessionExpiry()) { notes }
            server.enqueue(
                MockResponse().setBody(
                    """
                    {
                      "workflows": [
                        {
                          "workflowRunId": "wfr_legacy",
                          "workflowId": "wf_1",
                          "botId": "bot_1",
                          "status": "RUNNING",
                          "stepCount": 2,
                          "completedSteps": 0,
                          "currentStepIndex": 0
                        },
                        {
                          "workflowRunId": "wfr_new",
                          "workflowId": "wf_2",
                          "botId": "bot_1",
                          "status": "RUNNING",
                          "stepCount": 3,
                          "completedSteps": 1,
                          "currentStepIndex": 1,
                          "delegation": {
                            "stepIndex": 1,
                            "generation": 2,
                            "delegationStatus": "RUNNING",
                            "afRunId": "af_run_7",
                            "verificationPending": true
                          },
                          "verifiedStepIndexes": [0]
                        }
                      ]
                    }
                    """.trimIndent(),
                ),
            )
            val runs = workspace.flowRuns(current).getOrThrow()
            assertEquals("/api/bots/workflows?includeDelegation=1", server.takeRequest().path)
            assertEquals(2, runs.size)
            assertEquals(null, runs[0].delegation)
            assertEquals(null, runs[0].verifiedStepIndexes)
            assertEquals("af_run_7", runs[1].delegation?.afRunId)
            assertEquals(true, runs[1].delegation?.verificationPending)
            assertEquals(listOf(0), runs[1].verifiedStepIndexes)
        }
    }

    @Test
    fun agentFlowApiServiceSendsIncludeDelegationQueryOnWorkflowEndpoints() = runBlocking {
        MockWebServer().use { server ->
            val current = host.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = current
            val registry = ActiveHostRegistry().apply { update(current.baseUrl, null, current.id, current.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            server.enqueue(MockResponse().setBody("""{"workflows":[]}"""))
            server.enqueue(MockResponse().setBody("""{"steps":[],"handoffs":[]}"""))
            server.enqueue(MockResponse().setBody("""{"workflowRun":{"workflowRunId":"wfr_1","status":"RUNNING"}}"""))

            assertTrue(api.getWorkflowRuns(botId = "bot_1", limit = 20).isSuccessful)
            assertTrue(api.getWorkflowRunSteps("wfr_1").isSuccessful)
            assertTrue(
                api.completeWorkflowHandoff(
                    "wfr_1",
                    "ho_1",
                    CompleteWorkflowHandoffRequestDto(output = buildJsonObject { put("approved", true) }),
                ).isSuccessful,
            )

            assertEquals("/api/bots/workflows?botId=bot_1&limit=20&includeDelegation=1", server.takeRequest().path)
            assertEquals("/api/bots/workflows/wfr_1/steps?includeDelegation=1", server.takeRequest().path)
            assertEquals("/api/bots/workflows/wfr_1/handoffs/ho_1/complete?includeDelegation=1", server.takeRequest().path)
        }
    }
}
