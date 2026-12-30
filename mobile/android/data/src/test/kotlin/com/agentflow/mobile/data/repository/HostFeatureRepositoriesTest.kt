package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.CompletionCheckUsage
import com.agentflow.mobile.core.model.CompletionCheckUsageFailure
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import kotlinx.collections.immutable.persistentListOf
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.BotChatMessagesResponseDto
import com.agentflow.mobile.core.network.dto.BotChatSendRequestDto
import com.agentflow.mobile.core.network.dto.BotChatSendResponseDto
import com.agentflow.mobile.core.network.dto.BotRunCreatedDto
import com.agentflow.mobile.core.network.dto.BotRunPromptRequestDto
import com.agentflow.mobile.core.network.dto.BotRunPromptResponseDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.EstopReleaseChallengeResponseDto
import com.agentflow.mobile.core.network.dto.EstopRequestDto
import com.agentflow.mobile.core.network.dto.EstopResponseDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitRequestDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitResponseDto
import com.agentflow.mobile.core.network.dto.MobileDeviceDto
import com.agentflow.mobile.core.network.dto.MobileDevicesResponseDto
import com.agentflow.mobile.core.network.dto.PushEnabledDto
import com.agentflow.mobile.core.network.dto.PushTokenRequestDto
import com.agentflow.mobile.core.network.dto.PushTokenResponseDto
import com.agentflow.mobile.core.network.dto.RevokeDeviceResponseDto
import java.security.MessageDigest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class HostFeatureRepositoriesTest {

    @Test
    fun contextUsageRejectsOtherSessionAndAcceptsNextMatchingResponse() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, api, registry)
            for (invalid in listOf(
                """{"sessionId":"bot:42","contextUsage":{"usageStatus":"observed","usedTokens":99,"usedPercent":99}}""",
                """{"sessionId":"room:42","contextUsage":null}""",
                """{"sessionId":"room:42","contextUsage":{"usageStatus":"unavailable"}}""",
                """{"sessionId":"room:42","contextUsage":{"usageStatus":"unknown","usedTokens":0}}""",
                """{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","contextWindowTokens":200000}}""",
                """{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedPercent":41}}""",
            )) {
                server.enqueue(MockResponse().setBody(invalid))
                assertTrue(repo.sessionUsage(host, "room:42").isFailure)
            }
            server.enqueue(MockResponse().setBody("""{"sessionId":"room:42","contextUsage":{"usageStatus":"unknown","contextWindowTokens":200000}}"""))
            server.enqueue(MockResponse().setBody("""{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedTokens":0,"usedPercent":0}}"""))
            server.enqueue(MockResponse().setBody("""{"sessionId":"room:42","contextUsage":{"usageStatus":"observed","usedTokens":41,"usedPercent":41}}"""))
            val unknown = repo.sessionUsage(host, "room:42").getOrThrow()
            assertNull(unknown.percent)
            assertEquals(200000L, unknown.capacity)
            val zero = repo.sessionUsage(host, "room:42").getOrThrow()
            assertEquals(0L, zero.used)
            assertEquals(0.0, zero.percent)
            assertEquals(41.0, repo.sessionUsage(host, "room:42").getOrThrow().percent)
            val request = server.takeRequest()
            assertEquals("/api/usage/sessions/room:42", request.path)
            assertEquals("Bearer test-token", request.getHeader("Authorization"))
            server.enqueue(MockResponse().setResponseCode(401))
            assertTrue(repo.sessionUsage(host, "room:42").exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(registry.snapshot()?.isRevoked == true)
        }
    }

    @Test
    fun contextUsageCarriesServerModelAndCompactionOwnerAndKeepsMissingValuesUnknown() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, api, registry)
            server.enqueue(MockResponse().setBody("""{"sessionId":"bot:42","contextUsage":{"model":"model-a","usageStatus":"observed","usedTokens":41,"usedPercent":41,"compaction":{"owner":"desk","source":"desk_bot_window","inheritedFrom":null,"thresholdPercent":null,"recentMessagesWindow":20,"scope":"conversation","conversationId":"conv-42","autoCompactCount":2,"manualCompactCount":0,"totalCompactCount":2,"deskCompactCount":1,"providerCompactCount":1,"countStatus":"exact"}}}"""))
            server.enqueue(MockResponse().setBody("""{"sessionId":"bot:42","contextUsage":{"model":" ","usageStatus":"unknown","compaction":{"owner":""}}}"""))
            server.enqueue(MockResponse().setBody("""{"sessionId":"bot:42","contextUsage":{"usageStatus":"unknown"}}"""))
            val known = repo.sessionUsage(host, "bot:42").getOrThrow()
            assertEquals("model-a", known.model)
            assertEquals("desk", known.compactionOwner)
            repeat(2) {
                val unknown = repo.sessionUsage(host, "bot:42").getOrThrow()
                assertNull(unknown.model)
                assertNull(unknown.compactionOwner)
            }
        }
    }

    @Test
    fun automaticTurnUsageKeepsUnknownApartFromZero() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, api, registry)
            suspend fun read(field: String, session: String = "s-1"): Result<CompletionCheckUsage?> {
                val whole = """{"turns":9,"totalTokens":99999,"costUsd":9.9,"unpricedTurns":0}"""
                server.enqueue(MockResponse().setBody("""{"sessionId":"$session","totals":$whole,"turns":[]$field}"""))
                return repo.completionCheckUsage(host, "s-1")
            }
            fun field(turns: String, unknown: Int, status: String, totals: String) =
                ""","completionChecks":{"turns":$turns,"unknownTurns":$unknown,"usageStatus":"$status","totals":$totals}"""
            val priced = """{"turns":2,"totalTokens":18400,"inputTokens":18000,"costUsd":0.31,"unpricedTurns":0}"""
            val unpriced = """{"turns":2,"totalTokens":18400,"costUsd":0,"unpricedTurns":1}"""

            assertEquals(CompletionCheckUsage(2, 0, 18_400, 0.31), read(field("2", 0, "observed", priced)).getOrThrow())
            assertEquals(CompletionCheckUsage(2, 0, 18_400), read(field("2", 0, "observed", unpriced)).getOrThrow())
            assertEquals(CompletionCheckUsage(3, 1, 18_400, 0.31), read(field("3", 1, "partial", priced)).getOrThrow())
            assertEquals(CompletionCheckUsage(2), read(field("2", 0, "partial", priced)).getOrThrow())
            assertEquals(CompletionCheckUsage(2), read(field("2", 2, "unknown", "null")).getOrThrow())
            assertEquals(CompletionCheckUsage(2), read(field("2", 0, "a_new_status", priced)).getOrThrow())
            for (missing in listOf("", ""","completionChecks":null""", ""","completionChecks":[]""", field("null", 0, "observed", priced))) {
                assertNull(missing, read(missing).getOrThrow())
            }
            fun reason(result: Result<CompletionCheckUsage?>) =
                (result.exceptionOrNull() as CompletionCheckUsageFailure).reason
            assertNull(reason(read(field("2", 0, "observed", priced), session = "s-2")))
            assertEquals("/api/usage/sessions/s-1", server.takeRequest().path)

            suspend fun refused(status: Int, body: String): String? {
                server.enqueue(MockResponse().setResponseCode(status).setBody(body))
                return reason(repo.completionCheckUsage(host, "s-1"))
            }
            assertNull(refused(500, ""))
            assertEquals("처리하지 못했습니다 (internal)", refused(500, """{"error":{"code":"internal","message":"usage ledger is busy"}}"""))
            assertNull(refused(500, """{"error":{"message":"usage ledger is busy"}}"""))
            assertEquals(
                "대화를 찾을 수 없습니다. 새로 고친 뒤 다시 확인해 주세요.",
                refused(404, """{"error":{"code":"session_not_found","message":"session s-1 not found"}}"""),
            )
            assertEquals(
                "보기만 권한으로 연결된 기기에서는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.",
                refused(403, """{"error":{"code":"mobile_scope_denied","message":"scope denied"}}"""),
            )
            assertEquals(
                "이 프로젝트에 접근할 권한이 없습니다.",
                refused(403, """{"error":{"code":"project_forbidden","message":"project forbidden"}}"""),
            )
            val other = host.copy(id = "other-desk")
            hosts.activeProfile.value = other
            assertTrue(repo.completionCheckUsage(host, "s-1").isFailure)
        }
    }

    @Test
    fun aConversationWithAutomaticTurnsIsReadWithoutWaitingForItsUsage() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            server.enqueue(
                MockResponse().setBody(
                    """{"session":{"id":"s-1","projectId":"proj-1","title":"대화","status":"idle","provider":"local-llm"},
                        "turns":[],"items":[{"sessionId":"s-1","turnId":"t-1","position":1,"item":{"id":"cc_1","kind":"completion_check",
                        "state":"reported","status":"passed","returnedCount":1,"autoTurnIds":["t-2"]}}]}""",
                ),
            )
            val detail = ProjectSessionRepositoryImpl(hosts, api).loadSession("s-1").getOrThrow()
            assertEquals(listOf("t-2"), detail.completionChecks.single().autoTurnIds)
            assertEquals(1, server.requestCount)
            assertEquals("/api/sessions/s-1", server.takeRequest().path)
        }
    }

    @Test
    fun unchangedSessionPollReusesDecodedDetailAndNoStoreDropsIt() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token", "h", 1L) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = ProjectSessionRepositoryImpl(hosts, api, null, SessionDetailCache(registry))
            fun session(title: String) = MockResponse().setHeader("ETag", "\"$title\"").setBody(
                """{"session":{"id":"s-1","projectId":"p-1","title":"$title","status":"running","provider":"local-llm","afRun":"run-1"},
                    "items":[{"sessionId":"s-1","turnId":"t-1","position":0,"item":{"id":"m-1","kind":"assistant_message","text":"$title"}}]}""",
            )
            fun snapshot() = MockResponse().setHeader("ETag", "W/\"snap\"")
                .setBody("""{"serverVersion":"1","generatedAt":"t","af":{"runs":[{"run":"run-1","card_state":"BLOCKED"}]}}""")
            val notModified = MockResponse().setResponseCode(304)
            suspend fun poll(vararg responses: MockResponse): Pair<ProjectSessionDetail, List<String?>> {
                responses.forEach(server::enqueue)
                val detail = repo.loadSession("s-1").getOrThrow()
                return detail to responses.map { server.takeRequest().getHeader("If-None-Match") }
            }

            val (first, firstTags) = poll(session("v1"), snapshot())
            val (second, secondTags) = poll(notModified, notModified)
            assertEquals(listOf(null, null), firstTags)
            assertEquals(listOf("\"v1\"", "W/\"snap\""), secondTags)
            assertSame(first.messages, second.messages)
            assertEquals(CardState.BLOCKED, second.session.linkedCardState)
            assertEquals(first, second)

            val (third, thirdTags) = poll(session("v2").setHeader("Cache-Control", "no-store"), notModified)
            val (fourth, fourthTags) = poll(session("v3"), notModified)
            assertEquals("\"v1\"", thirdTags.first())
            assertEquals("v2", third.session.title)
            assertNull(fourthTags.first())
            assertEquals("v3", fourth.session.title)
        }
    }

    @Test
    fun overlappingSessionPollsKeepEachEtagWithItsOwnDetail() = runTest {
        MockWebServer().use { server ->
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token", "h", 1L) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = ProjectSessionRepositoryImpl(FakeHostRepository(), api, null, SessionDetailCache(registry))
            val entered = CountDownLatch(1)
            val release = CountDownLatch(1)
            val calls = AtomicInteger()
            fun session(title: String) = MockResponse().setHeader("ETag", "\"$title\"")
                .setBody("""{"session":{"id":"s-1","projectId":"p-1","title":"$title","status":"running","provider":"local-llm"}}""")
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse = when (calls.incrementAndGet()) {
                    1 -> session("v1")
                    2 -> {
                        entered.countDown()
                        check(release.await(10, TimeUnit.SECONDS))
                        MockResponse().setResponseCode(304)
                    }
                    3 -> session("v2")
                    else -> MockResponse().setResponseCode(304)
                }
            }
            suspend fun title() = repo.loadSession("s-1").getOrThrow().session.title
            fun tag() = server.takeRequest(10, TimeUnit.SECONDS)?.getHeader("If-None-Match")

            assertEquals("v1", title())
            assertNull(tag())
            val held = async(start = CoroutineStart.UNDISPATCHED) { title() }
            try {
                assertEquals("\"v1\"", tag())
                assertTrue(entered.await(10, TimeUnit.SECONDS))
                assertEquals("v2", title())
                assertEquals("\"v1\"", tag())
            } finally {
                release.countDown()
            }
            assertEquals("v1", held.await())
            assertEquals("v2", title())
            assertEquals("\"v2\"", tag())
        }
    }

    @Test
    fun changedCredentialOrHostNeverReusesCachedSessionDetail() = runTest {
        MockWebServer().use { first ->
            MockWebServer().use { second ->
                val registry = ActiveHostRegistry()
                fun connect(server: MockWebServer, token: String) =
                    registry.update(server.url("/").toString().trimEnd('/'), token, "h", 1L)
                val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
                val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
                val repo = ProjectSessionRepositoryImpl(FakeHostRepository(), api, null, SessionDetailCache(registry))
                fun session(title: String) = MockResponse().setHeader("ETag", "\"$title\"")
                    .setBody("""{"session":{"id":"s-1","projectId":"p-1","title":"$title","status":"idle","provider":"local-llm"}}""")
                suspend fun title() = repo.loadSession("s-1").getOrThrow().session.title

                connect(first, "token-a")
                first.enqueue(session("a"))
                assertEquals("a", title())
                assertNull(first.takeRequest().getHeader("If-None-Match"))

                connect(first, "token-b")
                first.enqueue(session("b"))
                assertEquals("b", title())
                assertNull(first.takeRequest().getHeader("If-None-Match"))

                first.dispatcher = object : Dispatcher() {
                    override fun dispatch(request: RecordedRequest): MockResponse {
                        connect(second, "token-b")
                        return MockResponse().setResponseCode(304)
                    }
                }
                second.enqueue(session("c"))
                assertEquals("c", title())
                assertEquals("\"b\"", first.takeRequest().getHeader("If-None-Match"))
                assertNull(second.takeRequest().getHeader("If-None-Match"))
            }
        }
    }

    @Test
    fun contextUsageRejectsChangedEndpointWithSameHostAndSessionIds() = runTest {
        MockWebServer().use { first ->
            MockWebServer().use { second ->
                val hosts = FakeHostRepository()
                val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = first.url("/").toString().trimEnd('/'))
                val next = host.copy(baseUrl = second.url("/").toString().trimEnd('/'))
                hosts.activeProfile.value = host
                val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
                val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
                val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
                val repo = UsageRepositoryImpl(hosts, api, registry)
                first.enqueue(MockResponse().setBody("""{"sessionId":"bot:42","contextUsage":{"usageStatus":"observed","usedTokens":4}}"""))
                second.enqueue(MockResponse().setBody("""{"sessionId":"bot:42","contextUsage":{"usageStatus":"observed","usedTokens":17}}"""))
                assertEquals(4L, repo.sessionUsage(host, "bot:42").getOrThrow().used)
                registry.update(next.baseUrl, "test-token", next.id, next.pairedAtEpochMs)
                assertTrue(repo.sessionUsage(host, "bot:42").isFailure)
                assertTrue(repo.sessionUsage(next, "bot:42").isFailure)
                hosts.activeProfile.value = next
                assertTrue(repo.sessionUsage(host, "bot:42").isFailure)
                assertEquals(0, second.requestCount)
                assertEquals(17L, repo.sessionUsage(next, "bot:42").getOrThrow().used)
                assertEquals(1, second.requestCount)
            }
        }
    }

    @Test
    fun composerDirectoryMapsExactEndpointsFiltersKindsAndNormalizesSafeNames() = runTest {
        assertFalse(ComposerDirectoryTarget.Home.hasFiles)
        assertFalse(ComposerDirectoryTarget.Bot("bot-1").hasFiles)
        assertTrue(ComposerDirectoryTarget.Project("proj-1").hasFiles)
        assertTrue(ComposerDirectoryTarget.Session("sess-1").hasFiles)
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, api, registry)

            server.enqueue(
                MockResponse().setBody(
                    """[
                        {"name":"qa-summary","description":"QA","kind":"skill"},
                        {"name":"skill:code-review","description":"CR","kind":"skill"},
                        {"name":"qa-summary","description":"Dup","kind":"skill"},
                        {"name":"deploy","description":"Cmd","kind":"command"},
                        {"name":"/pm proj","description":"Bad1","kind":"skill"},
                        {"name":"bad space","description":"Bad2","kind":"skill"},
                        {"name":"bad/slash","description":"Bad3","kind":"skill"},
                        {"name":"bad@at","description":"Bad4","kind":"skill"},
                        {"name":"bad\"quote","description":"Bad5","kind":"skill"},
                        {"name":"bad\nline","description":"Bad6","kind":"skill"},
                        {"name":"bad\u202Ebidi","description":"Bad7","kind":"skill"},
                        {"name":"..","description":"Bad8","kind":"skill"}
                    ]""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """[
                        {"name":"tdd","description":"TDD","kind":"skill"},
                        {"name":"lint","description":"Cmd","kind":"command"}
                    ]""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{
                        "root":"/repo",
                        "truncated":false,
                        "entries":[
                            {"path":"src","kind":"dir","sizeBytes":0},
                            {"path":"README.md","kind":"file","sizeBytes":12},
                            {"path":"docs/release notes.md","kind":"file","sizeBytes":20},
                            {"path":"README.md","kind":"file","sizeBytes":12},
                            {"path":"/etc/passwd","kind":"file","sizeBytes":1},
                            {"path":"../secret.env","kind":"file","sizeBytes":1},
                            {"path":"src/../secret.env","kind":"file","sizeBytes":1},
                            {"path":"./src/a.kt","kind":"file","sizeBytes":1},
                            {"path":"src//a.kt","kind":"file","sizeBytes":1},
                            {"path":"src\\a.kt","kind":"file","sizeBytes":1},
                            {"path":"C:/Windows/win.ini","kind":"file","sizeBytes":1},
                            {"path":"bad@file.kt","kind":"file","sizeBytes":1},
                            {"path":"bad\"file.kt","kind":"file","sizeBytes":1},
                            {"path":"bad\nfile.kt","kind":"file","sizeBytes":1}
                        ]
                    }""",
                ),
            )
            server.enqueue(MockResponse().setBody("""[{"name":"diagnose","description":"Diag","kind":"skill"}]"""))
            server.enqueue(
                MockResponse().setBody(
                    """{"root":"/repo","truncated":false,"entries":[{"path":"app/Main.kt","kind":"file","sizeBytes":99},{"path":"app","kind":"dir","sizeBytes":0}]}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{
                        "botId":"bot-1",
                        "skills":[
                            {"skillId":"qa-id","name":"qa-summary"},
                            {"skillId":"korean-skill","name":"한국어 스킬 이름"},
                            {"skillId":"fallback-id","name":" "},
                            {"skillId":"null-name-id"},
                            {"skillId":"bad/id","name":"bad space"}
                        ],
                        "items":[]
                    }""",
                ),
            )

            assertEquals(
                listOf("qa-summary", "code-review", "deploy"),
                repo.composerDirectory(host, ComposerDirectoryTarget.Home, skills = true).getOrThrow(),
            )
            assertEquals(
                listOf("tdd", "lint"),
                repo.composerDirectory(host, ComposerDirectoryTarget.Project("proj-1"), skills = true).getOrThrow(),
            )
            assertEquals(
                listOf("README.md", "docs/release notes.md"),
                repo.composerDirectory(host, ComposerDirectoryTarget.Project("proj-1"), skills = false).getOrThrow(),
            )
            assertEquals(
                listOf("diagnose"),
                repo.composerDirectory(host, ComposerDirectoryTarget.Session("sess-1"), skills = true).getOrThrow(),
            )
            assertEquals(
                listOf("app/Main.kt"),
                repo.composerDirectory(host, ComposerDirectoryTarget.Session("sess-1"), skills = false).getOrThrow(),
            )
            assertEquals(
                listOf("qa-id", "korean-skill", "fallback-id", "null-name-id"),
                repo.composerDirectory(host, ComposerDirectoryTarget.Bot("bot-1"), skills = true).getOrThrow(),
            )
            assertEquals(
                emptyList<String>(),
                repo.composerDirectory(host, ComposerDirectoryTarget.Home, skills = false).getOrThrow(),
            )
            assertEquals(
                emptyList<String>(),
                repo.composerDirectory(host, ComposerDirectoryTarget.Bot("bot-1"), skills = false).getOrThrow(),
            )

            assertEquals(6, server.requestCount)
            val expectedPaths = listOf(
                "/api/commands",
                "/api/projects/proj-1/commands",
                "/api/projects/proj-1/files",
                "/api/sessions/sess-1/commands",
                "/api/sessions/sess-1/files",
                "/api/bots/bot-1/skills",
            )
            for (expectedPath in expectedPaths) {
                val req = server.takeRequest()
                assertEquals("GET", req.method)
                assertEquals(expectedPath, req.path)
                assertEquals("Bearer test-token", req.getHeader("Authorization"))
            }
        }
    }

    @Test
    fun composerDirectoryRejectsInvalidTargetsReadOnlyMalformedAndChangedHosts() = runTest {
        MockWebServer().use { first ->
            MockWebServer().use { second ->
                val hosts = FakeHostRepository()
                val host = requireNotNull(hosts.activeProfile.value).copy(
                    baseUrl = first.url("/").toString().trimEnd('/'),
                    pairedAtEpochMs = 1_000L,
                )
                val readOnlyHost = host.copy(scope = "mobile:readonly")
                val next = host.copy(baseUrl = second.url("/").toString().trimEnd('/'), pairedAtEpochMs = 2_000L)
                hosts.activeProfile.value = host
                val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
                val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
                val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
                val repo = UsageRepositoryImpl(hosts, api, registry)

                for (invalidTarget in listOf(
                    ComposerDirectoryTarget.Project(""),
                    ComposerDirectoryTarget.Project(".."),
                    ComposerDirectoryTarget.Session("a/b"),
                    ComposerDirectoryTarget.Session("a?x=1"),
                    ComposerDirectoryTarget.Bot(" "),
                    ComposerDirectoryTarget.Bot("a\\b"),
                )) {
                    assertTrue(repo.composerDirectory(host, invalidTarget, skills = true).isFailure)
                    assertTrue(repo.composerDirectory(host, invalidTarget, skills = false).isFailure)
                }
                assertEquals(0, first.requestCount)

                hosts.activeProfile.value = readOnlyHost
                assertTrue(repo.composerDirectory(readOnlyHost, ComposerDirectoryTarget.Home, skills = true).isFailure)
                assertTrue(repo.composerDirectory(readOnlyHost, ComposerDirectoryTarget.Project("p1"), skills = false).isFailure)
                assertEquals(0, first.requestCount)

                hosts.activeProfile.value = host
                first.enqueue(MockResponse().setBody("""{"botId":"bot-other","skills":[{"skillId":"qa"}]}"""))
                assertTrue(repo.composerDirectory(host, ComposerDirectoryTarget.Bot("bot-1"), skills = true).isFailure)
                first.enqueue(MockResponse().setBody("""{"botId":"bot-1"}"""))
                assertTrue(repo.composerDirectory(host, ComposerDirectoryTarget.Bot("bot-1"), skills = true).isFailure)
                first.enqueue(MockResponse().setBody("""{}"""))
                assertTrue(repo.composerDirectory(host, ComposerDirectoryTarget.Project("p1"), skills = false).isFailure)
                first.enqueue(MockResponse().setResponseCode(500))
                assertTrue(repo.composerDirectory(host, ComposerDirectoryTarget.Home, skills = true).isFailure)

                registry.update(next.baseUrl, "test-token", next.id, next.pairedAtEpochMs)
                assertTrue(repo.composerDirectory(host, ComposerDirectoryTarget.Home, skills = true).isFailure)
                assertTrue(repo.composerDirectory(next, ComposerDirectoryTarget.Home, skills = true).isFailure)
                hosts.activeProfile.value = next
                assertTrue(repo.composerDirectory(host, ComposerDirectoryTarget.Home, skills = true).isFailure)
                assertEquals(0, second.requestCount)

                second.enqueue(MockResponse().setBody("""[{"name":"ok-skill","description":"OK","kind":"skill"}]"""))
                assertEquals(
                    listOf("ok-skill"),
                    repo.composerDirectory(next, ComposerDirectoryTarget.Home, skills = true).getOrThrow(),
                )
                assertEquals(1, second.requestCount)

                second.enqueue(MockResponse().setResponseCode(401))
                assertTrue(
                    repo.composerDirectory(next, ComposerDirectoryTarget.Home, skills = true).exceptionOrNull()
                        is UnauthorizedSessionException,
                )
                assertTrue(registry.snapshot()?.isRevoked == true)
            }
        }
    }

    @Test
    fun bothComposersLoadScopedModelsAndSendOnlyTheSelectedAccountAndModel() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            val models = """{"models":[{"accountId":"sub-1","provider":"codex","model":"gpt-test","label":"Test subscription"}]}"""
            listOf(models, """{"ok":true,"conversationId":"conv"}""", models, """{"status":"sent"}""").forEach {
                server.enqueue(MockResponse().setBody(it))
            }
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val botRepo = BotChatRepositoryImpl(FakeHostRepository(), api)
            val sessionRepo = ProjectSessionRepositoryImpl(FakeHostRepository(), api)
            val botModel = botRepo.loadModels("b").getOrThrow().single()
            botRepo.sendMessage("b", "Hello", selection = botModel).getOrThrow()
            val sessionModel = sessionRepo.loadModels("s").getOrThrow().single()
            sessionRepo.sendMessage("s", "Hello", sessionModel).getOrThrow()
            for (path in listOf("/api/bots/b", "/api/sessions/s")) {
                assertEquals("$path/chat-models", server.takeRequest().path)
                val send = server.takeRequest()
                assertEquals("$path/messages", send.path)
                assertEquals(
                    json.parseToJsonElement("""{"accountId":"sub-1","model":"gpt-test"}"""),
                    json.parseToJsonElement(send.body.readUtf8()).jsonObject["modelSelection"],
                )
            }
        }
    }

    @Test
    fun composersDecodeAgyAndEffortsAndForwardSelectedEffortInModelSelection() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            val models = """{"models":[
                {"accountId":"host:codex","provider":"codex","providerLabel":"Codex","model":"gpt-5.4","label":"Codex · GPT-5.4","efforts":["low","medium","high","xhigh"],"defaultEffort":"high"},
                {"accountId":"host:agy","provider":"agy","providerLabel":"Antigravity","model":"gemini-4-neon-high","label":"Antigravity · Gemini 4 Neon (High)"}
            ]}"""
            listOf(
                models,
                """{"ok":true,"conversationId":"conv"}""",
                models,
                """{"status":"sent"}""",
                models,
                """{"status":"running","sessionId":"orch-1"}""",
                """{"status":"running","sessionId":"orch-1"}""",
            ).forEach {
                server.enqueue(MockResponse().setBody(it))
            }
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val botRepo = BotChatRepositoryImpl(FakeHostRepository(), api)
            val sessionRepo = ProjectSessionRepositoryImpl(FakeHostRepository(), api)
            val homeRepo = QuickInstructionRepositoryImpl(FakeHostRepository(), api, registry)

            val botModels = botRepo.loadModels("b").getOrThrow()
            assertEquals(2, botModels.size)
            assertEquals("Codex", botModels[0].providerLabel)
            assertEquals(listOf("low", "medium", "high", "xhigh"), botModels[0].efforts)
            assertEquals("high", botModels[0].defaultEffort)
            assertEquals("agy", botModels[1].provider)
            assertEquals("Antigravity", botModels[1].providerLabel)
            assertTrue(botModels[1].efforts.isEmpty())

            botRepo.sendMessage("b", "Hello", selection = botModels[0].withEffort("xhigh")).getOrThrow()
            val sessionModels = sessionRepo.loadModels("s").getOrThrow()
            sessionRepo.sendMessage("s", "Hello", sessionModels[1]).getOrThrow()
            val homeModels = homeRepo.loadModels("orch-1").getOrThrow()
            homeRepo.send("orch-1", "Home prompt", homeModels[0].withEffort("low")).getOrThrow()
            homeRepo.send("orch-1", "Reset effort", homeModels[0].withEffort(null)).getOrThrow()

            assertEquals("/api/bots/b/chat-models", server.takeRequest().path)
            val botSend = json.parseToJsonElement(server.takeRequest().body.readUtf8()).jsonObject
            assertEquals(
                json.parseToJsonElement("""{"accountId":"host:codex","model":"gpt-5.4","effort":"xhigh"}"""),
                botSend["modelSelection"],
            )

            assertEquals("/api/sessions/s/chat-models", server.takeRequest().path)
            val sessionSend = json.parseToJsonElement(server.takeRequest().body.readUtf8()).jsonObject
            assertEquals(
                json.parseToJsonElement("""{"accountId":"host:agy","model":"gemini-4-neon-high"}"""),
                sessionSend["modelSelection"],
            )

            assertEquals("/api/sessions/orch-1/chat-models", server.takeRequest().path)
            val homeSend = json.parseToJsonElement(server.takeRequest().body.readUtf8()).jsonObject
            assertEquals(
                json.parseToJsonElement("""{"accountId":"host:codex","model":"gpt-5.4","effort":"low"}"""),
                homeSend["modelSelection"],
            )

            val resetSend = json.parseToJsonElement(server.takeRequest().body.readUtf8()).jsonObject
            assertEquals(
                json.parseToJsonElement("""{"accountId":"host:codex","model":"gpt-5.4","effort":null}"""),
                resetSend["modelSelection"],
            )
        }
    }

    @Test
    fun quickInstructionResolvesHomeSessionLoadsHistoryModelsAndForwardsModelSelection() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setBody(
                    """{"session":{"id":"orch-1","status":"idle","role":"orchestrator","provider":"claude","model":"claude-sonnet-4-5"},"seq":1}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{"models":[{"accountId":"sub-home","provider":"codex","model":"gpt-home","label":"Codex · gpt-home"}]}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{"status":"running","sessionId":"orch-1"}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{
                        "session":{"id":"orch-1","status":"idle","role":"orchestrator","provider":"codex","model":"gpt-home"},
                        "items":[
                            {"sessionId":"orch-1","threadId":"t1","turnId":"turn-1","position":1,"item":{"id":"u1","kind":"user_message","input":{"text":"오늘 할 일 정리해 줘"}}},
                            {"sessionId":"orch-1","threadId":"t1","turnId":"turn-1","position":2,"item":{"id":"a1","kind":"assistant_message","text":"1. PR 확인\n2. 테스트 점검"}}
                        ]
                    }""",
                ),
            )

            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val repo = QuickInstructionRepositoryImpl(FakeHostRepository(), api, registry)

            val resolved = repo.resolveSession().getOrThrow()
            assertEquals("orch-1", resolved.sessionId)
            assertEquals("claude-sonnet-4-5", resolved.model)

            val models = repo.loadModels("orch-1").getOrThrow()
            val selected = models.single()
            assertEquals("Codex · gpt-home", selected.label)

            val receipt = repo.send("orch-1", "오늘 할 일 정리해 줘", selected).getOrThrow()
            assertEquals("running", receipt.status)
            assertEquals("orch-1", receipt.sessionId)

            val detail = repo.loadSession("orch-1").getOrThrow()
            assertEquals(2, detail.messages.size)
            assertEquals(BotChatRole.USER, detail.messages[0].role)
            assertEquals("오늘 할 일 정리해 줘", detail.messages[0].content)
            assertEquals(BotChatRole.ASSISTANT, detail.messages[1].role)
            assertTrue(detail.messages[1].content.contains("PR 확인"))

            assertEquals("/api/orchestration/orchestrator", server.takeRequest().path)
            assertEquals("/api/sessions/orch-1/chat-models", server.takeRequest().path)
            val sendReq = server.takeRequest()
            assertEquals("/api/orchestration/orchestrator/messages", sendReq.path)
            val sendBody = json.parseToJsonElement(sendReq.body.readUtf8()).jsonObject
            assertEquals(
                json.parseToJsonElement("""{"text":"오늘 할 일 정리해 줘"}"""),
                sendBody["input"],
            )
            assertEquals(
                json.parseToJsonElement("""{"accountId":"sub-home","model":"gpt-home"}"""),
                sendBody["modelSelection"],
            )
            assertEquals("/api/sessions/orch-1", server.takeRequest().path)
        }
    }

    @Test
    fun homeProjectRequestAndConfirmDecodeDeliveredAmbiguousAndRejectTraversal() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setBody(
                    """{"kind":"ambiguous_project_target","bindingId":"bind-1","homeMessageId":"hm-1","reason":"multiple_matches","candidates":[{"projectId":"p1","name":"Alpha","targetEpoch":"11"},{"projectId":"p2","projectName":"Alpha 2","targetEpoch":"12"}],"wakes":0}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{"kind":"delivered","bindingId":"bind-1","homeMessageId":"hm-1","projectId":"p1","sessionId":"pm-1"}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(409).setBody("""{"error":{"code":"binding_already_consumed","message":"already consumed"}}"""),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{"kind":"direct_routed","bindingId":"bind-2","homeMessageId":"hm-2","projectId":"p1","sessionId":"pm-1"}""",
                ),
            )

            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val repo = QuickInstructionRepositoryImpl(FakeHostRepository(), api, registry)

            val amb = repo.sendHomeProjectRequest(
                com.agentflow.mobile.core.model.HomeProjectRequestInput(
                    content = "Run CI",
                    projectName = "Alpha",
                ),
            ).getOrThrow() as com.agentflow.mobile.core.model.HomeProjectRequestResult.Ambiguous
            assertEquals("bind-1", amb.bindingId)
            assertEquals("multiple_matches", amb.reason)
            assertEquals(listOf("Alpha", "Alpha 2"), amb.candidates.map { it.projectName })

            val confirmed = repo.confirmHomeProjectRequest(
                "bind-1",
                com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput(
                    content = "Run CI",
                    targetProjectId = "p1",
                    targetEpoch = "11",
                ),
            ).getOrThrow() as com.agentflow.mobile.core.model.HomeProjectRequestResult.Delivered
            assertEquals("pm-1", confirmed.sessionId)

            val conflict = repo.confirmHomeProjectRequest(
                "bind-1",
                com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput(
                    content = "Run CI",
                    targetProjectId = "p1",
                    targetEpoch = "11",
                ),
            )
            assertTrue(conflict.isFailure)
            assertTrue(conflict.exceptionOrNull()!!.message!!.contains("이미 처리된 요청이에요"))

            val legacyKind = repo.sendHomeProjectRequest(
                com.agentflow.mobile.core.model.HomeProjectRequestInput(
                    content = "Check kind",
                    targetProjectId = "p1",
                ),
            )
            assertTrue(legacyKind.isFailure)

            val traversal = repo.confirmHomeProjectRequest(
                "../bad",
                com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput(
                    content = "Run CI",
                    targetProjectId = "p1",
                    targetEpoch = "11",
                ),
            )
            assertTrue(traversal.isFailure)

            val dotBinding = repo.confirmHomeProjectRequest(
                ".",
                com.agentflow.mobile.core.model.ConfirmHomeProjectRequestInput(
                    content = "Run CI",
                    targetProjectId = "p1",
                    targetEpoch = "11",
                ),
            )
            assertTrue(dotBinding.isFailure)

            val firstReq = server.takeRequest()
            assertEquals("/api/orchestration/home/project-request", firstReq.path)
            val secondReq = server.takeRequest()
            assertEquals("/api/orchestration/home/project-request/bind-1/confirm", secondReq.path)
        }
    }

    @Test
    fun quickInstructionRefusesReadonlyMobileSessionWithoutCallingHost() = runTest {
        val readonlyHost = FakeHostRepository().apply {
            activeProfile.value = HostProfile(
                id = "pair-ro",
                displayName = "desk.tail9f.ts.net",
                baseUrl = "https://desk.tail9f.ts.net",
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                scope = "mobile:readonly",
                isActive = true,
            )
        }
        val repo = QuickInstructionRepositoryImpl(readonlyHost, StubApiService(), ActiveHostRegistry())
        val failure = repo.send("orch-1", "테스트 실행해 줘")
        assertTrue(failure.isFailure)
        assertTrue(failure.exceptionOrNull()!!.message!!.contains("보기만"))
    }

    @Test
    fun emptyBotHistoryAcceptsNullConversationIdFromHost() = runTest {
        val api = object : StubApiService() {
            override suspend fun getBotMessages(botId: String, conversationId: String?, afterSeq: Int?, limit: Int?) =
                Response.success(kotlinx.serialization.json.Json.decodeFromString<BotChatMessagesResponseDto>(
                    """{"ok":true,"botId":"b","conversationId":null,"messages":[]}""",
                ))
        }
        val history = BotChatRepositoryImpl(FakeHostRepository(), api).loadMessages("b").getOrThrow()
        assertNull(history.conversationId)
        assertTrue(history.messages.isEmpty())
    }

    @Test
    fun genUiSubmitSendsOnlyTheValuesAndReturnsTheApprovalTheHostCreated() = runTest {
        var seen: Triple<String, String, GenUiSubmitRequestDto>? = null
        val api = object : StubApiService() {
            override suspend fun submitGenUiBlock(botId: String, blockId: String, request: GenUiSubmitRequestDto, binding: HostBinding?): Response<GenUiSubmitResponseDto> {
                seen = Triple(botId, blockId, request)
                return Response.success(201, GenUiSubmitResponseDto(blockId = blockId, approvalId = "apr_1", cardId = "apr:apr_1", actionClass = "write_external"))
            }
        }
        val result = GenUiRepositoryImpl(FakeHostRepository(), api).submit("bot-1", "gen_abc", mapOf("name" to "써니")).getOrThrow()
        assertEquals("apr_1", result.approvalId)
        assertEquals("apr:apr_1", result.cardId)
        assertEquals("bot-1", seen?.first)
        assertEquals("gen_abc", seen?.second)
        assertEquals(mapOf("name" to "써니"), seen?.third?.values)
    }

    @Test
    fun genUiSubmitFailureNamesTheHostCodeAndIsNeverAccepted() = runTest {
        var code = "block_not_open"
        var status = 409
        val api = object : StubApiService() {
            override suspend fun submitGenUiBlock(botId: String, blockId: String, request: GenUiSubmitRequestDto, binding: HostBinding?): Response<GenUiSubmitResponseDto> =
                Response.error(status, """{"error":{"code":"$code","message":"m"}}""".toResponseBody())
        }
        val repo = GenUiRepositoryImpl(FakeHostRepository(), api)
        val legacyDup = repo.submit("b", "g1", emptyMap()).exceptionOrNull()
        assertTrue(legacyDup is com.agentflow.mobile.core.model.GenUiAlreadySubmittedException)
        assertTrue(legacyDup!!.message!!.contains("block_not_open"))
        code = "block_already_submitted"; status = 409
        val serverDup = repo.submit("b", "g2", emptyMap()).exceptionOrNull()
        assertTrue(serverDup is com.agentflow.mobile.core.model.GenUiAlreadySubmittedException)
        assertTrue(serverDup!!.message!!.contains("block_already_submitted"))
        code = "bot_not_active"; status = 409
        val botInactive = repo.submit("b", "g3", emptyMap()).exceptionOrNull()
        assertFalse(botInactive is com.agentflow.mobile.core.model.GenUiAlreadySubmittedException)
        assertTrue(botInactive!!.message!!.contains("bot_not_active"))
        code = "mobile_scope_denied"; status = 403
        val denied = repo.submit("b", "g4", emptyMap()).exceptionOrNull()
        assertTrue(denied is SecurityException)
        assertTrue(denied!!.message!!.contains("읽기 전용"))
        code = "invalid_values"; status = 400
        assertTrue(repo.submit("b", "g5", emptyMap()).isFailure)
        code = "estop_active"; status = 423
        assertTrue(repo.submit("b", "g6", emptyMap()).exceptionOrNull()!!.message!!.contains("전체 봇 멈춤"))
        code = "unauthorized"; status = 401
        assertTrue(repo.submit("b", "g7", emptyMap()).exceptionOrNull() is com.agentflow.mobile.domain.repository.UnauthorizedSessionException)
    }

    @Test
    fun genUiSubmitDecodesNumericExpiresAt201AndBlocksReadOnlyBeforeDispatch() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            server.enqueue(
                MockResponse().setResponseCode(201).setBody(
                    """
                    {
                      "blockId": "blk-c13a",
                      "approvalId": "apr-c13a-1",
                      "cardId": "apr:apr-c13a-1",
                      "runId": null,
                      "actionClass": "write_external",
                      "payloadSha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                      "policyEpoch": 3,
                      "expiresAt": 1765588000000,
                      "values": {"target": "prod"}
                    }
                    """.trimIndent(),
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"block_already_submitted","message":"GenUI block already submitted"}}""",
                ),
            )
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))

            val ownerRepo = GenUiRepositoryImpl(FakeHostRepository(), api)
            val first = ownerRepo.submit("bot-1", "blk-c13a", mapOf("target" to "prod")).getOrThrow()
            assertEquals("blk-c13a", first.blockId)
            assertEquals("apr-c13a-1", first.approvalId)
            assertEquals("apr:apr-c13a-1", first.cardId)
            assertEquals("write_external", first.actionClass)

            val repeated = ownerRepo.submit("bot-1", "blk-c13a", mapOf("target" to "prod")).exceptionOrNull()
            assertTrue(repeated is com.agentflow.mobile.core.model.GenUiAlreadySubmittedException)
            assertEquals(1, server.requestCount)

            val dupErr = GenUiRepositoryImpl(FakeHostRepository(), api)
                .submit("bot-1", "blk-c13a", mapOf("target" to "prod")).exceptionOrNull()
            assertTrue(dupErr is com.agentflow.mobile.core.model.GenUiAlreadySubmittedException)
            assertEquals("block_already_submitted", (dupErr as com.agentflow.mobile.core.model.GenUiAlreadySubmittedException).errorCode)
            assertEquals(2, server.requestCount)

            val readonlyProfile = com.agentflow.mobile.core.model.HostProfile(
                id = "ro-desk",
                displayName = "desk.tail9f.ts.net",
                baseUrl = server.url("/").toString().trimEnd('/'),
                transportKind = com.agentflow.mobile.core.model.TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                scope = "mobile:readonly",
                isActive = true,
            )
            val readonlyHost = object : com.agentflow.mobile.domain.repository.HostConnectionRepository {
                override val profiles = kotlinx.coroutines.flow.MutableStateFlow(listOf(readonlyProfile))
                override val activeProfile = kotlinx.coroutines.flow.MutableStateFlow<com.agentflow.mobile.core.model.HostProfile?>(readonlyProfile)
                override val vpnState = kotlinx.coroutines.flow.MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
                override suspend fun saveAndActivateProfile(profile: com.agentflow.mobile.core.model.HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String) = readonlyProfile
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) = Result.success(readonlyProfile)
                override suspend fun probeHost(baseUrl: String, bearerToken: String?) = com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
                override suspend fun activeBearerToken() = "tok"
                override suspend fun signOutActiveDevice() = Result.success(Unit)
                override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
            }
            val roResult = GenUiRepositoryImpl(readonlyHost, api).submit("bot-1", "blk-c13a", mapOf("target" to "prod"))
            assertTrue(roResult.exceptionOrNull() is SecurityException)
            assertEquals(2, server.requestCount)
        }
    }

    @Test
    fun devicesListKeepsScopeLastSeenAndCurrentMarker() = runTest {
        val api = object : StubApiService() {
            override suspend fun getMobileDevices(): Response<MobileDevicesResponseDto> = Response.success(
                MobileDevicesResponseDto(
                    devices = listOf(
                        MobileDeviceDto("d1", "Pixel 9", "mobile:standard", "2026-11-26T00:00:00Z", true, biometricKeyRegistered = true),
                        MobileDeviceDto("d2", "iPhone 16 Pro", "mobile:readonly", "", false),
                    ),
                    push = PushEnabledDto(apns = false, fcm = true),
                ),
            )
        }
        val overview = DeviceRepositoryImpl(FakeHostRepository(), api).load().getOrThrow()
        assertEquals(2, overview.devices.size)
        assertTrue(overview.devices[0].isCurrent)
        assertEquals("mobile:standard", overview.devices[0].scope)
        assertEquals(1_795_651_200_000L, overview.devices[0].lastSeenEpochMs)
        assertEquals(0L, overview.devices[1].lastSeenEpochMs)
        assertFalse(overview.devices[1].isCurrent)
        assertTrue(overview.devices[0].biometricKeyRegistered)
        assertFalse(overview.devices[1].biometricKeyRegistered)
        assertTrue(overview.fcmEnabled)
        assertFalse(overview.apnsEnabled)
    }

    @Test
    fun revokeCurrentForgetsTheProfileOnlyAfterTheHostRevoked() = runTest {
        var revoked = false
        val api = object : StubApiService() {
            override suspend fun revokeCurrentDevice(): Response<RevokeDeviceResponseDto> =
                if (revoked) Response.success(RevokeDeviceResponseDto(true, "d1"))
                else Response.error(403, """{"error":{"code":"device_revoke_own_only"}}""".toResponseBody())
        }
        val host = FakeHostRepository()
        val repo = DeviceRepositoryImpl(host, api)
        assertTrue(repo.revokeCurrent().isFailure)
        assertTrue(host.removed.isEmpty())
        revoked = true
        assertTrue(repo.revokeCurrent().isSuccess)
        assertEquals(listOf("pair-desk"), host.removed)
    }

    @Test
    fun revokeCurrentTreats401AsAlreadyRevokedAndRemovesProfile() = runTest {
        val api = object : StubApiService() {
            override suspend fun revokeCurrentDevice(): Response<RevokeDeviceResponseDto> =
                Response.error(401, """{"error":{"code":"unauthorized"}}""".toResponseBody())
        }
        val host = FakeHostRepository()
        val repo = DeviceRepositoryImpl(host, api)
        assertTrue(repo.revokeCurrent().isSuccess)
        assertEquals(listOf("pair-desk"), host.removed)
    }

    @Test
    fun evidenceRepositoryTreatsSessionFileEvidenceUnavailable409AsEmptyWithoutError() = runTest {
        var errorCode = "session_file_evidence_unavailable"
        val api = object : StubApiService() {
            override suspend fun getSessionDiff(
                sessionId: String,
                request: DiffRequestDto,
                host: HostBinding?,
            ): Response<DiffResultDto> =
                Response.error(
                    409,
                    """{"error":{"code":"$errorCode","message":"unavailable"}}""".toResponseBody("application/json".toMediaType()),
                )
        }
        val repo = EvidenceRepositoryImpl(FakeHostRepository(), api)
        val target = EvidenceTarget(
            runId = "run-1",
            projectId = "proj-1",
            title = "증거 테스트",
            cardState = CardState.WORKING,
            sessionId = "sess-1",
            headSha = null,
            actions = emptyList(),
        )

        val empty = repo.loadEvidence(target).getOrThrow()
        assertTrue(empty.files.isEmpty())
        assertNull(empty.diffUnavailableReason)

        errorCode = "other_conflict"
        val conflict = repo.loadEvidence(target).getOrThrow()
        assertTrue(conflict.files.isEmpty())
        assertEquals("Diff를 불러오지 못했습니다 (HTTP 409).", conflict.diffUnavailableReason)
    }

    @Test
    fun pushRegistrationSendsAnFcmTokenAndReportsWhetherTheServerCanPush() = runTest {
        var sent: PushTokenRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun registerPushToken(request: PushTokenRequestDto, binding: HostBinding?): Response<PushTokenResponseDto> {
                sent = request
                return Response.success(PushTokenResponseDto(registered = true, platform = "fcm", serverPushEnabled = false))
            }
        }
        val enabled = PushRegistrationRepositoryImpl(FakeHostRepository(), api).registerFcmToken("token-12345678").getOrThrow()
        assertEquals("fcm", sent?.platform)
        assertEquals("token-12345678", sent?.token)
        assertFalse(enabled)
    }

    @Test
    fun pushRegistrationSerializesQuietHoursInWireShapeAndOmitsWhenNull() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val json = NetworkModule.provideJson()
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val repo = PushRegistrationRepositoryImpl(hosts, api)
            val serverBody = """{"ok":true,"registered":true,"platform":"fcm","serverPushEnabled":false}"""
            server.enqueue(MockResponse().setBody(serverBody))
            server.enqueue(MockResponse().setBody(serverBody))

            val enabled = repo.registerFcmToken(
                token = "token-quiet-1",
                quietHours = PushQuietHours(
                    enabled = false,
                    start = "22:00",
                    end = "07:00",
                    timezone = "Asia/Seoul",
                ),
            ).getOrThrow()
            assertFalse(enabled)

            val withQuiet = server.takeRequest()
            assertEquals("POST", withQuiet.method)
            assertEquals("/api/mobile/push-token", withQuiet.path)
            val body = json.parseToJsonElement(withQuiet.body.readUtf8()).jsonObject
            assertEquals("fcm", body["platform"]?.jsonPrimitive?.content)
            assertEquals("token-quiet-1", body["token"]?.jsonPrimitive?.content)
            val quiet = requireNotNull(body["quietHours"]?.jsonObject)
            assertEquals(false, quiet["enabled"]?.jsonPrimitive?.boolean)
            assertEquals("22:00", quiet["start"]?.jsonPrimitive?.content)
            assertEquals("07:00", quiet["end"]?.jsonPrimitive?.content)
            assertEquals("Asia/Seoul", quiet["timezone"]?.jsonPrimitive?.content)

            repo.registerFcmToken("token-legacy-1").getOrThrow()
            val withoutQuiet = server.takeRequest()
            val legacyBody = json.parseToJsonElement(withoutQuiet.body.readUtf8()).jsonObject
            assertNull(legacyBody["quietHours"])
        }
    }

    private fun sha(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    private fun visual(sha: String) = VisualEvidence("ev_1", "art_1", "moru_screenshot_jpeg", sha, "")

    @Test
    fun evidenceImageIsAcceptedOnlyWhenItsHashMatchesTheRecordedOne() = runTest {
        val bytes = byteArrayOf(1, 2, 3, 4, 5)
        var requested: Pair<String, String?>? = null
        val api = object : StubApiService() {
            override suspend fun getQaEvidenceImage(evidenceId: String, artifactId: String?): Response<ResponseBody> {
                requested = evidenceId to artifactId
                return Response.success(bytes.toResponseBody("image/jpeg".toMediaType()), okhttp3.Headers.headersOf("Content-Type", "image/jpeg"))
            }
        }
        val repo = EvidenceImageRepositoryImpl(FakeHostRepository(), api)

        val ok = repo.load(visual(sha(bytes).uppercase())).getOrThrow()
        assertTrue(ok.matchesRecorded)
        assertEquals(sha(bytes), ok.sha256)
        assertEquals("image/jpeg", ok.mimeType)
        assertEquals("ev_1" to "art_1", requested)

        val tampered = repo.load(visual("0".repeat(64))).getOrThrow()
        assertFalse(tampered.matchesRecorded)
        assertEquals(sha(bytes), tampered.sha256)
    }

    @Test
    fun evidenceImageErrorsCarryTheHostCode() = runTest {
        val api = object : StubApiService() {
            override suspend fun getQaEvidenceImage(evidenceId: String, artifactId: String?): Response<ResponseBody> =
                Response.error(409, """{"error":{"code":"artifact_unverified"}}""".toResponseBody())
        }
        val error = EvidenceImageRepositoryImpl(FakeHostRepository(), api).load(visual("a".repeat(64))).exceptionOrNull()
        assertTrue(error!!.message!!.contains("artifact_unverified"))
    }

    @Test
    fun estopReleaseSendsTheChallengeIdAndSignatureOnly() = runTest {
        var request: EstopRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun requestEstopReleaseChallenge(): Response<EstopReleaseChallengeResponseDto> =
                Response.success(EstopReleaseChallengeResponseDto("tbc_abc12345", "2026-11-26T00:01:00Z", "agentflow-bio-v1\ntbc_abc12345\nestop-release:4\n-"))

            override suspend fun setBotEstop(request: EstopRequestDto): Response<EstopResponseDto> {
                seen = request
                return Response.success(EstopResponseDto(estop = false, estopEpoch = 4))
            }
        }
        val repo = EstopRepositoryImpl(FakeHostRepository(), api)
        val challenge = repo.requestReleaseChallenge().getOrThrow()
        assertEquals("tbc_abc12345", challenge.id)
        assertEquals("agentflow-bio-v1\ntbc_abc12345\nestop-release:4\n-", challenge.signingPayload)
        val state = repo.release(challenge.id, "c2ln", "mobile_estop_release").getOrThrow()
        request = seen
        assertFalse(state.active)
        assertEquals(false, request?.active)
        assertEquals("tbc_abc12345", request?.biometricChallengeId)
        assertEquals("c2ln", request?.biometricSignature)
        val wire = com.agentflow.mobile.core.network.di.NetworkModule.provideJson().encodeToString(EstopRequestDto.serializer(), request!!)
        assertFalse(wire.contains("biometricVerified"))
    }

    private var seen: EstopRequestDto? = null

    @Test
    fun estopReleaseRefusalKeepsTheHaltAndNamesTheCode() = runTest {
        var code = "release_challenge_invalid"
        val api = object : StubApiService() {
            override suspend fun requestEstopReleaseChallenge(): Response<EstopReleaseChallengeResponseDto> =
                Response.error(409, """{"error":{"code":"estop_not_active"}}""".toResponseBody())

            override suspend fun setBotEstop(request: EstopRequestDto): Response<EstopResponseDto> =
                Response.error(403, """{"error":{"code":"$code"}}""".toResponseBody())
        }
        val repo = EstopRepositoryImpl(FakeHostRepository(), api)
        assertTrue(repo.requestReleaseChallenge().exceptionOrNull()!!.message!!.contains("estop_not_active"))
        assertTrue(repo.release("tbc_x", "sig", "r").exceptionOrNull()!!.message!!.contains("release_challenge_invalid"))
        code = "biometric_key_missing"
        assertTrue(repo.release("tbc_x", "sig", "r").exceptionOrNull()!!.message!!.contains("키가 등록돼 있지 않습니다"))
    }

    @Test
    fun biometricKeyRegistrationProvesTheKeyThenPostsOnlyThePublicKey() = runTest {
        var posted: String? = null
        var status = 200
        val api = object : StubApiService() {
            override suspend fun registerBiometricKey(request: com.agentflow.mobile.core.network.dto.BiometricKeyRequestDto): Response<Unit> {
                posted = request.publicKey
                return if (status == 200) Response.success(Unit)
                else Response.error(status, """{"error":{"code":"biometric_key_exists"}}""".toResponseBody())
            }
        }
        val keys = object : com.agentflow.mobile.domain.repository.BiometricKeyProvider {
            var available = true
            override fun publicKeyBase64(): String? = if (available) "U1BLSQ==" else null
        }
        val signer = FakeSigner()
        val repo = BiometricKeyRepositoryImpl(FakeHostRepository(), api, keys, signer)

        assertTrue(repo.register().isSuccess)
        assertEquals("U1BLSQ==", posted)
        assertEquals(listOf(com.agentflow.mobile.core.model.BiometricSigning.REGISTRATION_PROOF_PAYLOAD), signer.payloads)

        status = 409
        assertTrue(repo.register().exceptionOrNull()!!.message!!.contains("biometric_key_exists"))

        posted = null
        keys.available = false
        assertTrue(repo.register().isFailure)
        assertNull(posted)

        keys.available = true
        val refusedSigner = FakeSigner(Result.failure(IllegalStateException("지문 인증을 마치지 못했습니다")))
        assertTrue(BiometricKeyRepositoryImpl(FakeHostRepository(), api, keys, refusedSigner).register().isFailure)
        assertNull(posted)
    }

    @Test
    fun botChatLoadsHistoryAndSendsMessagesViaMessagesEndpoint() = runTest {
        var sentRequest: BotChatSendRequestDto? = null
        var requestedLimit: Int? = null
        val api = object : StubApiService() {
            override suspend fun getBotMessages(
                botId: String,
                conversationId: String?,
                afterSeq: Int?,
                limit: Int?,
            ): Response<BotChatMessagesResponseDto> {
                requestedLimit = limit
                return Response.success(
                    BotChatMessagesResponseDto(
                        ok = true,
                        conversationId = "conv_1",
                        botId = botId,
                        messages = listOf(
                            BotChatMessageDto(
                                messageId = "m1",
                                conversationId = "conv_1",
                                botId = botId,
                                seq = 1,
                                role = "user",
                                content = "오늘 일정 요약해줘",
                                createdAt = 1_795_651_200L,
                                contentRevision = 1L,
                            ),
                            BotChatMessageDto(
                                messageId = "m2",
                                conversationId = "conv_1",
                                botId = botId,
                                seq = 2,
                                role = "assistant",
                                content = "오후 2시 리뷰가 있습니다.",
                                createdAt = 1_795_651_205L,
                                contentRevision = 5L,
                            ),
                        ),
                    ),
                )
            }

            override suspend fun sendBotMessage(
                botId: String,
                request: BotChatSendRequestDto,
            ): Response<BotChatSendResponseDto> {
                sentRequest = request
                return Response.success(
                    201,
                    BotChatSendResponseDto(
                        ok = true,
                        conversationId = "conv_1",
                        userMessage = BotChatMessageDto(
                            messageId = "m3",
                            conversationId = "conv_1",
                            botId = botId,
                            seq = 3,
                            role = "user",
                            content = request.prompt,
                        ),
                        assistantMessage = BotChatMessageDto(
                            messageId = "m4",
                            conversationId = "conv_1",
                            botId = botId,
                            seq = 4,
                            role = "assistant",
                            content = "확인이 필요한 작업 1건이 있습니다.",
                        ),
                    ),
                )
            }
        }
        val repo = BotChatRepositoryImpl(FakeHostRepository(), api)
        val thread = repo.loadMessages("bot-coord").getOrThrow()
        assertEquals(100, requestedLimit)
        assertTrue(requestedLimit in 1..100)
        assertEquals("conv_1", thread.conversationId)
        assertEquals(2, thread.messages.size)
        assertEquals(BotChatRole.USER, thread.messages[0].role)
        assertEquals(1L, thread.messages[0].contentRevision)
        assertEquals(BotChatRole.ASSISTANT, thread.messages[1].role)
        assertEquals(5L, thread.messages[1].contentRevision)

        val result = repo.sendMessage("bot-coord", "상태 확인해줘", thread.conversationId).getOrThrow()
        assertEquals("상태 확인해줘", sentRequest?.prompt)
        assertEquals("conv_1", sentRequest?.conversationId)
        assertEquals("m3", result.userMessage?.messageId)
        assertEquals("m4", result.assistantMessage?.messageId)
    }

    @Test
    fun botChatFallsBackToRunsEndpointWhenMessagesRouteReturns404() = runTest {
        var runPrompt: String? = null
        val api = object : StubApiService() {
            override suspend fun getBotMessages(
                botId: String,
                conversationId: String?,
                afterSeq: Int?,
                limit: Int?,
            ): Response<BotChatMessagesResponseDto> = Response.error(404, "{}".toResponseBody())

            override suspend fun sendBotMessage(
                botId: String,
                request: BotChatSendRequestDto,
            ): Response<BotChatSendResponseDto> = Response.error(404, "{}".toResponseBody())

            override suspend fun startBotRun(
                botId: String,
                request: BotRunPromptRequestDto,
            ): Response<BotRunPromptResponseDto> {
                runPrompt = request.prompt
                return Response.success(201, BotRunPromptResponseDto(run = BotRunCreatedDto(runId = "run_fallback_1")))
            }
        }
        val repo = BotChatRepositoryImpl(FakeHostRepository(), api)
        val emptyHistory = repo.loadMessages("bot-legacy").getOrThrow()
        assertTrue(emptyHistory.messages.isEmpty())

        val explicit = ChatModelOption("account", "codex", "model", "구독 모델")
        assertTrue(repo.sendMessage("bot-legacy", "빌드 확인", selection = explicit).isFailure)
        assertNull(runPrompt)
        val fallback = repo.sendMessage("bot-legacy", "빌드 확인").getOrThrow()
        assertEquals("빌드 확인", runPrompt)
        assertEquals("run_fallback_1", fallback.linkedRunId)
        assertEquals(BotChatRole.USER, fallback.userMessage?.role)
        assertEquals("빌드 확인", fallback.userMessage?.content)
    }

    @Test
    fun botChatLoadMessagesDoesNotTreatHttp405AsEmptyHistory() = runTest {
        val api = object : StubApiService() {
            override suspend fun getBotMessages(
                botId: String,
                conversationId: String?,
                afterSeq: Int?,
                limit: Int?,
            ): Response<BotChatMessagesResponseDto> = Response.error(405, "{}".toResponseBody())
        }
        val result = BotChatRepositoryImpl(FakeHostRepository(), api).loadMessages("bot-1")
        assertTrue(result.isFailure)
    }

    @Test
    fun sendBotMessageBackfillsTopLevelConversationIdWhenServerOmitsNestedConversationId() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            val botId = "b01a7f01-0003-4000-8000-af0000000003"
            val convId = "conv-$botId"
            server.enqueue(
                MockResponse().setResponseCode(201).setBody(
                    """
                    {
                      "ok": true,
                      "conversationId": "$convId",
                      "duplicate": false,
                      "userMessage": {
                        "messageId": "msg-user-5",
                        "role": "user",
                        "content": "조사해",
                        "seq": 5,
                        "phase": "done",
                        "isFinal": true
                      },
                      "assistantMessage": {
                        "messageId": "msg-asst-6",
                        "role": "assistant",
                        "content": "생각 중...",
                        "seq": 6,
                        "phase": "pending",
                        "isFinal": false,
                        "toolEvents": []
                      },
                      "pendingApprovals": [],
                      "toolEvents": []
                    }
                    """.trimIndent(),
                ),
            )
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val repo = BotChatRepositoryImpl(FakeHostRepository(), api)

            val sent = repo.sendMessage(botId, "조사해").getOrThrow()
            assertEquals(convId, sent.conversationId)
            assertEquals(convId, sent.userMessage?.conversationId)
            assertEquals(convId, sent.assistantMessage?.conversationId)
            assertEquals("조사해", sent.userMessage?.content)
            assertEquals("생각 중...", sent.assistantMessage?.content)
            assertEquals(com.agentflow.mobile.core.model.BotMessagePhase.PENDING, sent.assistantMessage?.phase)
            assertEquals(false, sent.assistantMessage?.isFinal)
        }
    }

    @Test
    fun loadBotMessagesDecodesServerPagePayloadAndBackfillsBlankRowConversationIdWithoutRewritingMismatch() = runTest {
        val json = NetworkModule.provideJson()
        MockWebServer().use { server ->
            val botId = "b01a7f01-0003-4000-8000-af0000000003"
            val convId = "conv-$botId"
            server.enqueue(
                MockResponse().setBody(
                    """
                    {
                      "ok": true,
                      "botId": "$botId",
                      "conversationId": "$convId",
                      "messages": [
                        {
                          "messageId": "msg-5",
                          "conversationId": "$convId",
                          "botId": "$botId",
                          "seq": 5,
                          "pageSeq": "5",
                          "role": "user",
                          "content": "조사해",
                          "contentRevision": 1,
                          "phase": "done",
                          "isFinal": true,
                          "clientMessageId": "mob-965cccbc",
                          "linkedRunId": null,
                          "linkedApprovalId": null,
                          "linkedProjectId": null,
                          "statusCode": null,
                          "reasonCode": null,
                          "toolEvents": [],
                          "createdAt": 1764755066000,
                          "toolOutputBlobId": null,
                          "truncated": false
                        },
                        {
                          "messageId": "msg-6",
                          "conversationId": "",
                          "botId": "$botId",
                          "seq": 6,
                          "pageSeq": "6",
                          "role": "assistant",
                          "content": "경쟁 레포 분석 완료",
                          "contentRevision": 1,
                          "phase": "done",
                          "isFinal": true,
                          "toolEvents": [{"kind":"tool","name":"web_search","detail":"repos"}],
                          "createdAt": 1764755172000,
                          "toolOutputBlobId": null,
                          "truncated": false
                        },
                        {
                          "messageId": "msg-other",
                          "conversationId": "conv-other",
                          "botId": "$botId",
                          "seq": 7,
                          "pageSeq": "7",
                          "role": "assistant",
                          "content": "다른 대화 메시지",
                          "contentRevision": 1,
                          "phase": "done",
                          "isFinal": true,
                          "toolEvents": [],
                          "createdAt": 1764755180000
                        }
                      ],
                      "items": [],
                      "hasMore": false,
                      "nextBeforeSeq": null
                    }
                    """.trimIndent(),
                ),
            )
            val registry = ActiveHostRegistry().apply { update(server.url("/").toString().trimEnd('/'), "test-token") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val repo = BotChatRepositoryImpl(FakeHostRepository(), api)

            val thread = repo.loadMessages(botId).getOrThrow()
            assertEquals(convId, thread.conversationId)
            assertEquals(3, thread.messages.size)
            assertEquals(convId, thread.messages[0].conversationId)
            assertEquals(convId, thread.messages[1].conversationId)
            assertEquals("conv-other", thread.messages[2].conversationId)
            assertEquals(1, thread.messages[1].toolEvents.size)
            assertEquals(com.agentflow.mobile.core.model.BotMessagePhase.DONE, thread.messages[1].phase)
        }
    }

    @Test
    fun stopConversationUsesEncodedConversationEndpointAndValidatesResponseWithoutPatchFallback() = runTest {
        MockWebServer().use { server ->
            val json = NetworkModule.provideJson()
            val hosts = FakeHostRepository()
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = baseUrl, scope = "mobile:standard")
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply {
                update(baseUrl, "test-token", host.id, host.pairedAtEpochMs)
            }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
            val repo = BotChatRepositoryImpl(hosts, api, registry)

            val botId = "bot a%1?x#y"
            val convId = "conv b%2?z#w"
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody("""{"ok":true,"botId":"$botId","conversationId":"$convId"}"""),
            )

            assertTrue(repo.stopConversation(botId, convId).isSuccess)
            val request = checkNotNull(server.takeRequest(5, TimeUnit.SECONDS))
            assertEquals("POST", request.method)
            assertEquals(
                "/api/bots/bot%20a%251%3Fx%23y/conversations/conv%20b%252%3Fz%23w/stop",
                request.requestUrl?.encodedPath,
            )
            assertEquals("{}", request.body.readUtf8())
            assertEquals(1, server.requestCount)

            val invalidCases = listOf(
                MockResponse().setResponseCode(403).setBody("""{"error":{"code":"mobile_forbidden","message":"denied"}}"""),
                MockResponse().setResponseCode(404).setBody("""{"error":{"code":"conversation_not_found","message":"missing"}}"""),
                MockResponse().setResponseCode(405).setBody("""{"error":{"code":"method_not_allowed","message":"nope"}}"""),
                MockResponse().setResponseCode(500).setBody("""{"error":{"code":"internal","message":"boom"}}"""),
                MockResponse().setResponseCode(200).setBody("""{"ok":false,"botId":"bot-1","conversationId":"conv-1"}"""),
                MockResponse().setResponseCode(200).setBody("""{"ok":true,"botId":"other","conversationId":"conv-1"}"""),
                MockResponse().setResponseCode(200).setBody("""{"ok":true,"botId":"bot-1","conversationId":"other"}"""),
                MockResponse().setResponseCode(200).setBody("""{"ok":true}"""),
            )
            for (mockResponse in invalidCases) {
                server.enqueue(mockResponse.setHeader("Content-Type", "application/json"))
                val failure = repo.stopConversation("bot-1", "conv-1")
                assertTrue(failure.isFailure)
                val recorded = checkNotNull(server.takeRequest(5, TimeUnit.SECONDS))
                assertEquals("POST", recorded.method)
                assertEquals("/api/bots/bot-1/conversations/conv-1/stop", recorded.requestUrl?.encodedPath)
            }
            server.enqueue(
                MockResponse()
                    .setResponseCode(401)
                    .setHeader("Content-Type", "application/json")
                    .setBody("""{"error":{"code":"unauthorized","message":"expired"}}"""),
            )
            val unauthorized = repo.stopConversation("bot-1", "conv-1")
            assertTrue(unauthorized.exceptionOrNull() is UnauthorizedSessionException)
            checkNotNull(server.takeRequest(5, TimeUnit.SECONDS))

            val countBeforeReject = server.requestCount
            assertTrue(repo.stopConversation("", "conv-1").isFailure)
            assertTrue(repo.stopConversation("bot-1", ".").isFailure)
            assertTrue(repo.stopConversation("bot-1", "..").isFailure)
            assertTrue(repo.stopConversation("bot/1", "conv-1").isFailure)
            assertTrue(repo.stopConversation("bot-1", "conv/1").isFailure)

            val readonlyRepo = BotChatRepositoryImpl(
                FakeHostRepository().apply {
                    activeProfile.value = host.copy(scope = "mobile:readonly")
                },
                api,
                registry,
            )
            assertTrue(readonlyRepo.stopConversation("bot-1", "conv-1").isFailure)
            assertTrue(BotChatRepositoryImpl(hosts, api).stopConversation("bot-1", "conv-1").isFailure)
            assertEquals(countBeforeReject, server.requestCount)
        }
    }

    @Test
    fun stopConversationRejectsWhenHostBindingChangesBeforeDispatch() = runTest {
        MockWebServer().use { serverA ->
            MockWebServer().use { serverB ->
                val json = NetworkModule.provideJson()
                val hosts = FakeHostRepository()
                val baseA = serverA.url("/").toString().trimEnd('/')
                val baseB = serverB.url("/").toString().trimEnd('/')
                val hostA = requireNotNull(hosts.activeProfile.value).copy(
                    id = "host-a",
                    baseUrl = baseA,
                    scope = "mobile:standard",
                )
                hosts.activeProfile.value = hostA
                val registry = ActiveHostRegistry().apply {
                    update(baseA, "token-a", hostA.id, hostA.pairedAtEpochMs)
                }
                val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
                val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, json))
                val repo = BotChatRepositoryImpl(hosts, api, registry)

                registry.update(baseB, "token-b", "host-b", hostA.pairedAtEpochMs + 1L)
                val result = repo.stopConversation("bot-1", "conv-1")
                assertTrue(result.isFailure)
                assertEquals(0, serverA.requestCount)
                assertEquals(0, serverB.requestCount)
            }
        }
    }

    @Test
    fun stopConversationRejectsWhenScopeDowngradesMidFlight() = runTest {
        val hosts = FakeHostRepository()
        val host = requireNotNull(hosts.activeProfile.value).copy(
            id = "host-a",
            baseUrl = "https://example.test",
            scope = "mobile:standard",
        )
        hosts.activeProfile.value = host
        val registry = ActiveHostRegistry().apply {
            update(host.baseUrl, "token-a", host.id, host.pairedAtEpochMs)
        }
        val api = object : StubApiService() {
            override suspend fun stopBotConversation(
                botId: String,
                conversationId: String,
                binding: HostBinding,
                body: com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto,
            ): Response<com.agentflow.mobile.core.network.dto.BotConversationStopResponseDto> {
                hosts.activeProfile.value = host.copy(scope = "mobile:readonly")
                return Response.success(
                    com.agentflow.mobile.core.network.dto.BotConversationStopResponseDto(
                        ok = true,
                        botId = botId,
                        conversationId = conversationId,
                    ),
                )
            }
        }
        val repo = BotChatRepositoryImpl(hosts, api, registry)
        assertTrue(repo.stopConversation("bot-1", "conv-1").isFailure)
    }

    @Test
    fun composerDirectoryCacheClearsOnHostSwitchScopeChangeAnd401() = runTest {
        MockWebServer().use { first ->
            MockWebServer().use { second ->
                val hosts = FakeHostRepository()
                val hostA = requireNotNull(hosts.activeProfile.value).copy(
                    id = "host-a",
                    baseUrl = first.url("/").toString().trimEnd('/'),
                    pairedAtEpochMs = 1_000L,
                    scope = "mobile:standard",
                )
                val hostB = hostA.copy(
                    id = "host-b",
                    baseUrl = second.url("/").toString().trimEnd('/'),
                    pairedAtEpochMs = 2_000L,
                )
                hosts.activeProfile.value = hostA
                val registry = ActiveHostRegistry().apply {
                    update(hostA.baseUrl, "token-a", hostA.id, hostA.pairedAtEpochMs)
                }
                val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
                val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
                val repo = UsageRepositoryImpl(hosts, api, registry)

                first.enqueue(MockResponse().setBody("""[{"name":"skill-a","description":"A","kind":"skill"}]"""))
                assertEquals(
                    listOf("skill-a"),
                    repo.composerDirectory(hostA, ComposerDirectoryTarget.Home, skills = true).getOrThrow(),
                )
                assertEquals(
                    listOf("skill-a"),
                    repo.cachedComposerDirectory(hostA, ComposerDirectoryTarget.Home, skills = true),
                )
                assertNull(
                    repo.cachedComposerDirectory(
                        hostA.copy(scope = "mobile:readonly"),
                        ComposerDirectoryTarget.Home,
                        skills = true,
                    ),
                )

                registry.update(hostB.baseUrl, "token-b", hostB.id, hostB.pairedAtEpochMs)
                hosts.activeProfile.value = hostB
                assertNull(repo.cachedComposerDirectory(hostA, ComposerDirectoryTarget.Home, skills = true))
                assertNull(repo.cachedComposerDirectory(hostB, ComposerDirectoryTarget.Home, skills = true))

                second.enqueue(MockResponse().setBody("""[{"name":"skill-b","description":"B","kind":"skill"}]"""))
                assertEquals(
                    listOf("skill-b"),
                    repo.composerDirectory(hostB, ComposerDirectoryTarget.Home, skills = true).getOrThrow(),
                )
                assertEquals(
                    listOf("skill-b"),
                    repo.cachedComposerDirectory(hostB, ComposerDirectoryTarget.Home, skills = true),
                )

                second.enqueue(MockResponse().setResponseCode(401))
                assertTrue(
                    repo.composerDirectory(hostB, ComposerDirectoryTarget.Home, skills = true).exceptionOrNull()
                        is UnauthorizedSessionException,
                )
                assertNull(repo.cachedComposerDirectory(hostB, ComposerDirectoryTarget.Home, skills = true))
            }
        }
    }

    @Test
    fun composerDirectoryPassesProviderFilterSupportsArbitraryProviderAndLegacyCompat() = runTest {
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, api, registry)

            server.enqueue(
                MockResponse().setBody(
                    """[
                        {"name":"ops:deploy","description":"Deploy env","kind":"command","provider":"provider-a","argumentHint":"<env>"},
                        {"name":"skill:forbidden","description":"Bad","kind":"command"},
                        {"name":"shared-skill","description":"Shared","kind":"skill"},
                        {"name":"other-cmd","description":"Other","kind":"command","provider":"provider-b"},
                        {"name":"custom-flow","description":"Flow","kind":"workflow","provider":"provider-a"}
                    ]""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """[
                        {"name":"future-cmd","description":"Future","kind":"command","provider":"nova-ai"},
                        {"name":"future-skill","description":"Future Skill","kind":"skill","provider":"nova-ai"},
                        {"name":"wrong-cmd","description":"Wrong","kind":"command","provider":"provider-a"}
                    ]""",
                ),
            )

            val providerAItems = repo.composerDirectoryItems(
                host,
                ComposerDirectoryTarget.Home,
                skills = true,
                provider = "  Provider-A ",
            ).getOrThrow()
            assertEquals(
                listOf(
                    ComposerDirectoryItem("ops:deploy", "command", "Deploy env", "provider-a", "<env>"),
                    ComposerDirectoryItem("shared-skill", "skill", "Shared", null, null),
                    ComposerDirectoryItem("custom-flow", "workflow", "Flow", "provider-a", null),
                ),
                providerAItems,
            )
            assertEquals(
                providerAItems,
                repo.cachedComposerDirectoryItems(host, ComposerDirectoryTarget.Home, skills = true, provider = "provider-a"),
            )
            assertNull(
                repo.cachedComposerDirectoryItems(host, ComposerDirectoryTarget.Home, skills = true, provider = "nova-ai"),
            )

            val novaItems = repo.composerDirectoryItems(
                host,
                ComposerDirectoryTarget.Project("proj-9"),
                skills = true,
                provider = "nova-ai",
            ).getOrThrow()
            assertEquals(
                listOf(
                    ComposerDirectoryItem("future-cmd", "command", "Future", "nova-ai", null),
                    ComposerDirectoryItem("future-skill", "skill", "Future Skill", "nova-ai", null),
                ),
                novaItems,
            )

            assertTrue(
                repo.composerDirectoryItems(
                    host,
                    ComposerDirectoryTarget.Home,
                    skills = true,
                    provider = "bad/provider?x=1",
                ).isFailure,
            )

            assertEquals(2, server.requestCount)
            assertEquals("/api/commands?provider=provider-a", server.takeRequest().path)
            assertEquals("/api/projects/proj-9/commands?provider=nova-ai", server.takeRequest().path)
        }
    }

    @Test
    fun composerDirectoryNormalizesProviderAliasesAndEnforcesSlashCommandValidation() = runTest {
        val directory = ProviderDirectory(
            entries = persistentListOf(
                ProviderEntry(
                    id = ProviderId("claude"),
                    displayName = "Claude",
                    aliases = persistentListOf("claude-code"),
                ),
                ProviderEntry(
                    id = ProviderId("agy"),
                    displayName = "AGY",
                    aliases = persistentListOf("antigravity"),
                ),
            ),
        )
        MockWebServer().use { server ->
            val hosts = FakeHostRepository()
            val host = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, api, registry)

            val long65 = "a".repeat(65)
            val exact64 = "b".repeat(64)
            server.enqueue(
                MockResponse().setBody(
                    """[
                        {"name":"claude-cmd","description":"OK","kind":"command","provider":"claude"},
                        {"name":"compact","description":"Reserved","kind":"command","provider":"claude"},
                        {"name":"compact:sub","description":"Reserved head","kind":"command","provider":"claude"},
                        {"name":"ops::check","description":"Empty seg","kind":"command","provider":"claude"},
                        {"name":"abc.def","description":"Bad char","kind":"command","provider":"claude"},
                        {"name":"$long65","description":"Too long","kind":"command","provider":"claude"},
                        {"name":"$exact64","description":"Boundary","kind":"command","provider":"claude"},
                        {"name":"agy-cmd","description":"Other","kind":"command","provider":"agy"}
                    ]""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """[
                        {"name":"agy-only","description":"AGY","kind":"command","provider":"agy"},
                        {"name":"claude-only","description":"Other","kind":"command","provider":"claude"}
                    ]""",
                ),
            )

            val claudeItems = repo.composerDirectoryItems(
                host,
                ComposerDirectoryTarget.Session("sess-sub"),
                skills = true,
                provider = "claude-code",
                providerDirectory = directory,
            ).getOrThrow()
            assertEquals(listOf("claude-cmd", exact64), claudeItems.map { it.name })

            val agyItems = repo.composerDirectoryItems(
                host,
                ComposerDirectoryTarget.Session("sess-sub"),
                skills = true,
                provider = "antigravity",
                providerDirectory = directory,
            ).getOrThrow()
            assertEquals(listOf("agy-only"), agyItems.map { it.name })

            assertEquals(2, server.requestCount)
            assertEquals("/api/sessions/sess-sub/commands?provider=claude", server.takeRequest().path)
            assertEquals("/api/sessions/sess-sub/commands?provider=agy", server.takeRequest().path)
        }
    }
}
