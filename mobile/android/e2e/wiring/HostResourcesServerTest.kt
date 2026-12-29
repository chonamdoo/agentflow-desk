package com.agentflow.mobile.e2e

import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.HostResourcesStore
import com.agentflow.mobile.data.repository.PushRegistrationRepositoryImpl
import com.agentflow.mobile.data.repository.SessionOverviewRepositoryImpl
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.File
import java.net.ServerSocket
import java.net.Socket
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class HostResourcesServerTest : WiringServerCase() {
    @Test
    fun realServerHostStatusReturnsResourcesAndDetectsTemporaryProjectServer() {
        val workDir = File(root, "host-res-proj").apply { mkdirs() }.canonicalFile
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"host-res-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")

        val port = ServerSocket(0).use { it.localPort }
        val serverProcess = ProcessBuilder(
            "python3",
            "-m",
            "http.server",
            port.toString(),
            "--bind",
            "127.0.0.1",
        )
            .directory(workDir)
            .redirectErrorStream(true)
            .start()

        try {
            val readyDeadline = System.currentTimeMillis() + 10_000L
            var listening = false
            while (System.currentTimeMillis() < readyDeadline && !listening) {
                listening = runCatching { Socket("127.0.0.1", port).use { true } }.getOrDefault(false)
                if (!listening) Thread.sleep(100L)
            }
            assertTrue("Temporary server failed to bind on port $port", listening)

            val token = pairedToken(MobileScope.MOBILE_STANDARD)
            val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
            val hosts = InMemoryHostRepository(listOf(device.host), token)
            val registry = ActiveHostRegistry().apply {
                update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
            }
            val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(http, json)
            val api = NetworkModule.provideApiService(retrofit)
            val store = HostResourcesStore(hosts, api, DeskRealtimeClient(http), registry)

            val deadline = System.currentTimeMillis() + 15_000L
            var detected = false
            var lastServers: Any? = null
            while (System.currentTimeMillis() < deadline && !detected) {
                val status = runBlocking { store.refresh().getOrThrow() }
                assertNotNull(status.hostResources)
                assertTrue(status.hostResources!!.cpuCores >= 1)
                val servers = status.servers.orEmpty()
                lastServers = servers
                val match = servers.firstOrNull { it.port == port && it.projectId == projectId }
                if (match != null) {
                    assertEquals("project", match.source)
                    assertEquals("http://localhost:$port", match.url)
                    val mobileFiltered = com.agentflow.mobile.ui.components.HostResourcesFormatter.sortAndFilterServers(
                        servers = servers,
                        currentProjectId = projectId,
                        mobileOnly = true,
                    )
                    assertTrue(mobileFiltered.all { it.source == "project" })
                    assertEquals(port, mobileFiltered.first().port)
                    detected = true
                } else {
                    Thread.sleep(500L)
                }
            }
            assertTrue(
                "Expected real temp server on port $port (project=$projectId, cwd=${workDir.absolutePath}) in /api/host/status; lastServers=$lastServers",
                detected,
            )
        } finally {
            serverProcess.destroyForcibly()
            serverProcess.waitFor()
        }
    }

    @Test
    fun pushTokenRoundTripsQuietHoursAndUnauthenticatedReturns401() {
        val paired = exchange(MobileScope.MOBILE_STANDARD)
        val deviceId = paired.text("sessionId")
        val token = paired.text("sessionToken")
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json))
        val repo = PushRegistrationRepositoryImpl(hosts, api, registry)

        val first = runBlocking {
            repo.registerFcmToken(
                token = "fcm-real-server-token-1",
                quietHours = PushQuietHours(
                    enabled = true,
                    start = "23:15",
                    end = "06:45",
                    timezone = "Asia/Seoul",
                ),
            )
        }
        assertTrue(first.isSuccess)

        val second = runBlocking {
            repo.registerFcmToken(
                token = "fcm-real-server-token-1",
                quietHours = PushQuietHours(
                    enabled = false,
                    start = "22:00",
                    end = "07:00",
                    timezone = "America/New_York",
                ),
            )
        }
        assertTrue(second.isSuccess)

        val removed = runBlocking { repo.remove() }
        assertTrue(removed.isSuccess)

        call("DELETE", "/api/mobile/devices/$deviceId")
        val unauth = runBlocking { repo.registerFcmToken("fcm-real-server-token-1") }
        assertTrue(unauth.isFailure)
        assertTrue(unauth.exceptionOrNull() is UnauthorizedSessionException)
    }

    @Test
    fun realServerSessionOverviewEndpointsWireWithGracefulFlowFallback() {
        val workDir = File(root, "overview-live-proj").apply { mkdirs() }.canonicalFile
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"overview-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Overview live"}""",
        ).text("sessionId")

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        val api = NetworkModule.provideApiService(retrofit)
        val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
        val sessionExpiry = SessionExpiry()
        val workspace = WorkspaceRepository(hosts, registry, workspaceApi, sessionExpiry) { error("unused") }
        val repo = SessionOverviewRepositoryImpl(hosts, api, workspace, registry, sessionExpiry)

        val endpoint = registry.snapshot()!!
        val artifactsResp = runBlocking { api.getTurnArtifacts(endpoint.binding, sessionId, origin = "turn") }
        assertTrue("Expected 200 from /api/artifacts, got ${artifactsResp.code()}", artifactsResp.isSuccessful)

        val githubResp = runBlocking { workspaceApi.sessionGithub(endpoint.binding, sessionId) }
        assertTrue("Expected 200 from /api/sessions/{id}/github, got ${githubResp.code()}", githubResp.isSuccessful)

        val flowResp = runBlocking { api.getSessionFlow(endpoint.binding, sessionId) }
        assertTrue(
            "Expected 200 or 404 from /api/sessions/{id}/flow, got ${flowResp.code()}",
            flowResp.isSuccessful || flowResp.code() == 404,
        )

        val overview = runBlocking { repo.loadOverview(device.host, sessionId).getOrThrow() }
        assertEquals(sessionId, overview.sessionId)
        assertNotNull(overview.diff)
    }
}
