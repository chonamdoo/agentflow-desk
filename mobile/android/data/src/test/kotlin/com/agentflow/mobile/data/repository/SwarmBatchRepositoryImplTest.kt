package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OptionalFieldPatch
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.SwarmSliceStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.SwarmBatchApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SwarmBatchRepositoryImplTest {

    private class FakeHostRepo(scope: String) : HostConnectionRepository {
        private val host = HostProfile(
            id = "host-3281",
            displayName = "Host 3281",
            baseUrl = "http://127.0.0.1:19381",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            environmentId = "env-3281",
            scope = scope,
            isActive = true,
            pairedAtEpochMs = 100L,
        )
        override val profiles = MutableStateFlow(listOf(host))
        override val activeProfile = MutableStateFlow<HostProfile?>(host)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = host
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(host)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok-3281"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private fun buildApi(server: MockWebServer): SwarmBatchApi {
        val registry = ActiveHostRegistry().apply {
            update(server.url("/").toString().trimEnd('/'), "tok-3281")
        }
        val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
        return NetworkModule.provideSwarmBatchApi(retrofit)
    }

    @Test
    fun listAndInspectParseCompositionAndRetryableFields() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = SwarmBatchRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "batches": [
                        {
                          "batchId": "batch-1",
                          "planSha": "abc123def4567890",
                          "state": "partial_failure",
                          "baseOid": "deadbeef",
                          "slices": [
                            {
                              "ref": "s1",
                              "sliceId": "slice-1",
                              "status": "failed",
                              "task": "Fix bug",
                              "ownedPaths": ["src/a.kt"],
                              "acceptanceCommand": "gradle test",
                              "provider": "provider-a",
                              "model": "model-1",
                              "effort": "high",
                              "retryable": true,
                              "composition": {
                                "selector": ".af/workflows/ship.json",
                                "label": "Ship Flow",
                                "disposition": "strict",
                                "sha256": "0123456789abcdef9999"
                              }
                            }
                          ]
                        }
                      ]
                    }
                    """.trimIndent(),
                ),
            )
            val listed = repo.listBatches("proj-1", state = "all", limit = 20).getOrThrow()
            val listReq = server.takeRequest()
            assertEquals("GET", listReq.method)
            assertEquals("/api/projects/proj-1/swarm/batches?state=all&limit=20", listReq.path)
            assertEquals(1, listed.size)
            val batch = listed.first()
            assertEquals(SwarmBatchState.PARTIAL_FAILURE, batch.state)
            assertTrue(batch.canRetry)
            assertEquals(listOf("s1"), batch.retryableSliceRefs)
            val slice = batch.slices.first()
            assertEquals(SwarmSliceStatus.FAILED, slice.status)
            assertEquals("Ship Flow", slice.composition?.label)
            assertEquals("strict", slice.composition?.disposition)
            assertEquals("ship.json", slice.composition?.fileName)
            assertEquals("0123456789ab", slice.composition?.sha256Short)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun approveSendsExactCompositionsShownAndMapsRefreshErrors() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = SwarmBatchRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "slices": [],
                      "dispatchError": { "code": "spawn_failed", "message": "runner busy" }
                    }
                    """.trimIndent(),
                ),
            )
            val ok = repo.approveBatch("proj-1", "batch-1", "sha-1", compositionsShown = false).getOrThrow()
            val firstReq = server.takeRequest()
            assertEquals("POST", firstReq.method)
            assertEquals("/api/projects/proj-1/swarm/batches/batch-1/approve", firstReq.path)
            val firstBody = Json.parseToJsonElement(firstReq.body.readUtf8()).jsonObject
            assertEquals("sha-1", firstBody["planSha"]?.jsonPrimitive?.content)
            assertFalse(firstBody["compositionsShown"]!!.jsonPrimitive.boolean)
            assertEquals("spawn_failed", ok.dispatchError?.code)

            for (code in listOf("composition_changed", "composition_not_shown", "plan_sha_mismatch")) {
                server.enqueue(
                    MockResponse().setResponseCode(409).setBody(
                        """{"error":{"code":"$code","message":"conflict"}}""",
                    ),
                )
                val err = repo.approveBatch("proj-1", "batch-1", "sha-1", compositionsShown = true)
                    .exceptionOrNull() as SwarmPlanException
                val req = server.takeRequest()
                val reqBody = Json.parseToJsonElement(req.body.readUtf8()).jsonObject
                assertTrue(reqBody["compositionsShown"]!!.jsonPrimitive.boolean)
                assertEquals(409, err.httpStatus)
                assertEquals(code, err.errorCode)
                assertTrue(err.needsRefresh)
            }
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun revisePreservesOmitNullAndSetSemanticsForEffortAndComposition() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val repo = SwarmBatchRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "batchId": "batch-1",
                      "planSha": "sha-new",
                      "previousPlanSha": "sha-old",
                      "state": "proposed",
                      "slices": []
                    }
                    """.trimIndent(),
                ),
            )
            val revised = repo.reviseBatch(
                projectId = "proj-1",
                batchId = "batch-1",
                planSha = "sha-old",
                baseOid = "base-1",
                slices = listOf(
                    SwarmSlicePatch(
                        ref = "s1",
                        task = "Keep both",
                        ownedPaths = listOf("a.kt"),
                        acceptanceCommand = "test",
                        provider = "p1",
                        model = "m1",
                        effortChange = OptionalFieldPatch.Unchanged,
                        compositionChange = OptionalFieldPatch.Unchanged,
                    ),
                    SwarmSlicePatch(
                        ref = "s2",
                        task = "Clear both",
                        ownedPaths = listOf("b.kt"),
                        acceptanceCommand = "test",
                        provider = "p1",
                        model = "m1",
                        effortChange = OptionalFieldPatch.Clear,
                        compositionChange = OptionalFieldPatch.Clear,
                    ),
                    SwarmSlicePatch(
                        ref = "s3",
                        task = "Set both",
                        ownedPaths = listOf("c.kt"),
                        acceptanceCommand = "test",
                        provider = "p1",
                        model = "m1",
                        effortChange = OptionalFieldPatch.Set("high"),
                        compositionChange = OptionalFieldPatch.Set("ship"),
                    ),
                ),
            ).getOrThrow()
            assertEquals("sha-new", revised.planSha)
            assertEquals("sha-old", revised.previousPlanSha)

            val req = server.takeRequest()
            assertEquals("PATCH", req.method)
            assertEquals("/api/projects/proj-1/swarm/batches/batch-1", req.path)
            val body = Json.parseToJsonElement(req.body.readUtf8()).jsonObject
            assertEquals("sha-old", body["planSha"]?.jsonPrimitive?.content)
            assertEquals("base-1", body["baseOid"]?.jsonPrimitive?.content)
            val slices = body["slices"]!!.jsonArray

            val s1 = slices[0].jsonObject
            assertFalse("effort" in s1)
            assertFalse("composition" in s1)

            val s2 = slices[1].jsonObject
            assertTrue("effort" in s2)
            assertTrue(s2["effort"] is JsonNull)
            assertTrue("composition" in s2)
            assertTrue(s2["composition"] is JsonNull)

            val s3 = slices[2].jsonObject
            assertEquals("high", s3["effort"]?.jsonPrimitive?.content)
            assertEquals("ship", s3["composition"]?.jsonPrimitive?.content)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun retryAndPermissionAndAuthErrorsAreMappedAccurately() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val stdRepo = SwarmBatchRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_STANDARD.wire), buildApi(server))
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "slices": [],
                      "retried": [{"sliceId":"plan-1:s1:2","projectId":"proj-1","mode":"plan","state":"approved","pinnedProvider":"claude","pinnedModel":"sonnet","pinnedEffort":"high"}],
                      "preserved": [{"sliceId":"plan-1:s2:1","projectId":"proj-1","mode":"plan","state":"submitted","pinnedProvider":"claude","pinnedModel":"sonnet"}],
                      "unknown": [],
                      "excludedCancelled": []
                    }
                    """.trimIndent(),
                ),
            )
            val retried = stdRepo.retryBatch("proj-1", "batch-1", "sha-1", listOf("s1")).getOrThrow()
            val retryReq = server.takeRequest()
            assertEquals("POST", retryReq.method)
            assertEquals("/api/projects/proj-1/swarm/batches/batch-1/retry", retryReq.path)
            val retryBody = Json.parseToJsonElement(retryReq.body.readUtf8()).jsonObject
            assertEquals("s1", retryBody["sliceRefs"]!!.jsonArray[0].jsonPrimitive.content)
            assertEquals(listOf("plan-1:s1:2"), retried.retried.map { it.sliceId })
            assertEquals("claude", retried.retried.single().provider)
            assertEquals(listOf("plan-1:s2:1"), retried.preserved.map { it.sliceId })

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "batches": [
                        {
                          "batchId": "batch-conflict",
                          "planSha": "sha-c",
                          "state": "conflict",
                          "slices": [
                            {
                              "ref": "s1",
                              "sliceId": "batch-conflict:s1:1",
                              "state": "submitted",
                              "status": "running",
                              "task": "Edit shared file",
                              "scopeDrift": [
                                {"run_id": "run-1", "slice_id": "batch-conflict:s1:1", "path": "src/shared.kt", "kind": "outside_owned_paths"}
                              ]
                            }
                          ],
                          "scope": {
                            "conflicts": [
                              {"run_a": "run-1", "run_b": "run-2", "overlapping_paths": ["src/shared.kt"], "declared_overlaps": [["a.kt", "b.kt"]]}
                            ],
                            "scopeDrift": [
                              {"run_id": "run-1", "slice_id": "batch-conflict:s1:1", "path": "src/shared.kt", "kind": "outside_owned_paths"}
                            ],
                            "completionWithheld": true,
                            "degraded": "git_timeout"
                          }
                        }
                      ]
                    }
                    """.trimIndent(),
                ),
            )
            val conflictBatch = stdRepo.listBatches("proj-1").getOrThrow().single()
            server.takeRequest()
            assertEquals("git_timeout", conflictBatch.scope.degraded)
            assertEquals("run-1", conflictBatch.scope.conflicts.single().runA)
            assertEquals("run-2", conflictBatch.scope.conflicts.single().runB)
            assertEquals(listOf("src/shared.kt"), conflictBatch.scope.conflicts.single().overlappingPaths)
            assertEquals(listOf("a.kt" to "b.kt"), conflictBatch.scope.conflicts.single().declaredOverlaps)
            assertEquals("src/shared.kt", conflictBatch.scope.scopeDrift.single().path)
            assertEquals("outside_owned_paths", conflictBatch.slices.single().scopeDrift.single().kind)

            server.enqueue(MockResponse().setResponseCode(403).setBody("""{"error":{"code":"owner_required","message":"no"}}"""))
            val ownerErr = stdRepo.rejectBatch("proj-1", "batch-1", "sha-1").exceptionOrNull() as SwarmPlanException
            server.takeRequest()
            assertEquals(403, ownerErr.httpStatus)
            assertEquals("owner_required", ownerErr.errorCode)
            assertFalse(ownerErr.needsRefresh)

            server.enqueue(MockResponse().setResponseCode(404).setBody("""{"error":{"code":"project_not_found","message":"no"}}"""))
            val projectErr = stdRepo.listBatches("other-proj").exceptionOrNull() as SwarmPlanException
            server.takeRequest()
            assertEquals(404, projectErr.httpStatus)
            assertEquals("project_not_found", projectErr.errorCode)

            server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized","message":"revoked"}}"""))
            val authErr = stdRepo.listBatches("proj-1").exceptionOrNull()
            server.takeRequest()
            assertTrue(authErr is UnauthorizedSessionException)

            val roRepo = SwarmBatchRepositoryImpl(FakeHostRepo(MobileScope.MOBILE_READONLY.wire), buildApi(server))
            val roErr = roRepo.approveBatch("proj-1", "batch-1", "sha-1", compositionsShown = false)
                .exceptionOrNull() as SwarmPlanException
            assertEquals(403, roErr.httpStatus)
            assertEquals("forbidden", roErr.errorCode)
            assertEquals(0, server.requestCount - 5)
        } finally {
            server.shutdown()
        }
    }
}
