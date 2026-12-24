package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.DesktopConnectionState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.RemoteAlivePolicy
import com.agentflow.mobile.core.model.QaArtifact
import com.agentflow.mobile.core.model.QaBlockedReason
import com.agentflow.mobile.core.model.QaJobState
import com.agentflow.mobile.core.model.QaOverallStatus
import com.agentflow.mobile.core.model.QaPlatform
import com.agentflow.mobile.core.model.QaRequestState
import com.agentflow.mobile.core.model.QaResumeAnchor
import com.agentflow.mobile.core.model.QaVerdict
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.HostResumeResponseDto
import com.agentflow.mobile.core.network.dto.HostStatusDto
import com.agentflow.mobile.core.network.dto.QaApproveRequestDto
import com.agentflow.mobile.core.network.dto.QaAttemptDto
import com.agentflow.mobile.core.network.dto.QaJobArtifactDto
import com.agentflow.mobile.core.network.dto.QaJobResultDto
import com.agentflow.mobile.core.network.dto.QaRequestDto
import com.agentflow.mobile.core.network.dto.QaRequestsResponseDto
import com.agentflow.mobile.core.network.dto.QaTestResultDto
import com.agentflow.mobile.data.mapper.DeskMappers
import java.security.MessageDigest
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import okhttp3.Headers
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class QaAndHostRepositoryTest {

    private fun hostRepoWithScope(scope: String): FakeHostRepository = FakeHostRepository().apply {
        val updated = HostProfile(
            id = "pair-desk",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scope,
            isActive = true,
        )
        profiles.value = listOf(updated)
        activeProfile.value = updated
    }

    private fun sampleRequestDto(
        state: String = "draft",
        attempts: List<QaAttemptDto> = emptyList(),
    ): QaRequestDto = QaRequestDto(
        requestId = "req-1",
        projectId = "proj-1",
        afRun = "run_91c4",
        cardKey = "card:#142",
        afRequestId = "afreq-1",
        commitSha = "7c1e4d9",
        suiteId = "af-mobile-smoke",
        suiteVersion = "v4",
        requiredPlatforms = listOf("android", "ios"),
        payloadSha256 = "c81b7f20ae44",
        state = state,
        approvedBy = if (state == "draft") null else "owner",
        approvedAt = if (state == "draft") null else "2026-11-27T01:00:00Z",
        attempts = attempts,
    )

    private fun errorResponse(code: Int, errorCode: String, message: String): ResponseBody =
        """{"error":{"code":"$errorCode","message":"$message"}}""".toResponseBody("application/json".toMediaType())

    @Test
    fun hostModeRepositoryFetchesStatusAndGatesResumeForReadonlyAndQuarantine() = runTest {
        var resumeCalls = 0
        val api = object : StubApiService() {
            override suspend fun getHostStatus(): Response<HostStatusDto> = Response.success(
                HostStatusDto(
                    mode = "boot-hold",
                    headlessHost = true,
                    canResume = true,
                    instanceId = "inst-abc",
                ),
            )

            override suspend fun resumeHost(body: EmptyJsonBodyDto): Response<HostResumeResponseDto> {
                resumeCalls += 1
                return Response.success(HostResumeResponseDto(ok = true, mode = "normal", restarting = true))
            }
        }

        val ownerRepo = HostModeRepositoryImpl(hostRepoWithScope("mobile:standard"), api)
        val status = ownerRepo.fetchStatus().getOrThrow()
        assertEquals(HostMode.BOOT_HOLD, status.mode)
        assertTrue(status.canResume)
        assertFalse(status.desktopConnected)
        assertEquals(DesktopConnectionState.UNKNOWN, status.desktopConnectionState)
        assertTrue(status.canUserResume("mobile:standard"))
        assertFalse(status.canUserResume("mobile:readonly"))

        val resumed = ownerRepo.resume().getOrThrow()
        assertTrue(resumed.ok)
        assertTrue(resumed.restarting)
        assertEquals(HostMode.NORMAL, resumed.mode)
        assertEquals(1, resumeCalls)

        val readonlyRepo = HostModeRepositoryImpl(hostRepoWithScope("mobile:readonly"), api)
        val readonlyResult = readonlyRepo.resume()
        assertTrue(readonlyResult.isFailure)
        assertEquals(1, resumeCalls)
        assertTrue(readonlyResult.exceptionOrNull()!!.message!!.contains("읽기 전용"))

        val forbiddenApi = object : StubApiService() {
            override suspend fun resumeHost(body: EmptyJsonBodyDto): Response<HostResumeResponseDto> =
                Response.error(409, errorResponse(409, "host_resume_forbidden", "quarantine mode"))
        }
        val quarantineResult = HostModeRepositoryImpl(hostRepoWithScope("mobile:standard"), forbiddenApi).resume()
        assertTrue(quarantineResult.isFailure)
        assertTrue(quarantineResult.exceptionOrNull()!!.message!!.contains("host_resume_forbidden"))
    }

    @Test
    fun hostStatusMapperDistinguishesTrueFalseNullAndOmittedDesktopConnected() {
        val json = Json { ignoreUnknownKeys = true }
        val omitted = DeskMappers.mapHostStatus(
            json.decodeFromString<HostStatusDto>(
                """{"mode":"normal","headlessHost":true,"canResume":false,"instanceId":"inst-omitted"}""",
            ),
        )
        assertFalse(omitted.desktopConnected)
        assertEquals(DesktopConnectionState.UNKNOWN, omitted.desktopConnectionState)
        assertEquals(HostMode.NORMAL, omitted.mode)
        assertTrue(omitted.headlessHost)
        assertFalse(omitted.canResume)
        assertEquals("inst-omitted", omitted.instanceId)
        assertFalse(RemoteAlivePolicy.shouldShow(omitted))

        val explicitNull = DeskMappers.mapHostStatus(
            json.decodeFromString<HostStatusDto>(
                """{"mode":"normal","headlessHost":false,"canResume":false,"instanceId":"inst-null","desktopConnected":null}""",
            ),
        )
        assertFalse(explicitNull.desktopConnected)
        assertEquals(DesktopConnectionState.UNKNOWN, explicitNull.desktopConnectionState)
        assertFalse(explicitNull.headlessHost)
        assertEquals("inst-null", explicitNull.instanceId)
        assertFalse(RemoteAlivePolicy.shouldShow(explicitNull))

        val explicitFalse = DeskMappers.mapHostStatus(
            json.decodeFromString<HostStatusDto>(
                """{"mode":"normal","headlessHost":true,"canResume":false,"instanceId":"inst-false","desktopConnected":false}""",
            ),
        )
        assertFalse(explicitFalse.desktopConnected)
        assertEquals(DesktopConnectionState.DISCONNECTED, explicitFalse.desktopConnectionState)
        assertTrue(RemoteAlivePolicy.shouldShow(explicitFalse))

        val explicitTrue = DeskMappers.mapHostStatus(
            json.decodeFromString<HostStatusDto>(
                """{"mode":"normal","headlessHost":true,"canResume":false,"instanceId":"inst-true","desktopConnected":true}""",
            ),
        )
        assertTrue(explicitTrue.desktopConnected)
        assertEquals(DesktopConnectionState.CONNECTED, explicitTrue.desktopConnectionState)
        assertFalse(RemoteAlivePolicy.shouldShow(explicitTrue))
    }

    @Test
    fun qaRepositoryApprovesForStandardAndRejectsReadonlyAnd403And409() = runTest {
        var capturedSha: String? = null
        val api = object : StubApiService() {
            override suspend fun approveQaRequest(
                requestId: String,
                request: QaApproveRequestDto,
            ): Response<QaRequestDto> {
                capturedSha = request.expectedPayloadSha256
                return Response.success(sampleRequestDto(state = "approved"))
            }
        }

        val ownerRepo = QaRepositoryImpl(hostRepoWithScope("mobile:standard"), api)
        val approved = ownerRepo.approveRequest("req-1", "c81b7f20ae44").getOrThrow()
        assertEquals("c81b7f20ae44", capturedSha)
        assertEquals(QaRequestState.APPROVED, approved.state)
        assertFalse(approved.isAfRunDone)

        val readonlyRepo = QaRepositoryImpl(hostRepoWithScope("mobile:readonly"), api)
        val readonlyDenied = readonlyRepo.approveRequest("req-1", "c81b7f20ae44")
        assertTrue(readonlyDenied.isFailure)
        assertTrue(readonlyDenied.exceptionOrNull()!!.message!!.contains("mobile_scope_denied"))

        val server403Api = object : StubApiService() {
            override suspend fun approveQaRequest(
                requestId: String,
                request: QaApproveRequestDto,
            ): Response<QaRequestDto> = Response.error(
                403,
                errorResponse(403, "mobile_scope_denied", "readonly"),
            )
        }
        val serverDenied = QaRepositoryImpl(hostRepoWithScope("mobile:standard"), server403Api)
            .approveRequest("req-1", "c81b7f20ae44")
        assertTrue(serverDenied.isFailure)
        assertTrue(serverDenied.exceptionOrNull()!!.message!!.contains("mobile_scope_denied"))

        val mismatchApi = object : StubApiService() {
            override suspend fun approveQaRequest(
                requestId: String,
                request: QaApproveRequestDto,
            ): Response<QaRequestDto> = Response.error(
                409,
                errorResponse(409, "payload_mismatch", "hash changed"),
            )
        }
        val mismatch = QaRepositoryImpl(hostRepoWithScope("mobile:standard"), mismatchApi)
            .approveRequest("req-1", "wrong")
        assertTrue(mismatch.isFailure)
        assertTrue(mismatch.exceptionOrNull()!!.message!!.contains("payload_mismatch"))
    }

    @Test
    fun qaRepositoryMapsListDetailCancelRerunAndVerifiesArtifactSha256() = runTest {
        val bytes = "png-evidence-bytes".toByteArray()
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
        val api = object : StubApiService() {
            override suspend fun getQaRequests(projectId: String?, afRun: String?): Response<QaRequestsResponseDto> =
                Response.success(
                    QaRequestsResponseDto(
                        requests = listOf(
                            sampleRequestDto(
                                state = "approved",
                                attempts = listOf(
                                    QaAttemptDto(
                                        platform = "android",
                                        attempt = 1,
                                        state = "reported",
                                        cause = "initial",
                                        result = QaJobResultDto(
                                            status = "PASS",
                                            builtCommitSha = "7c1e4d9",
                                            artifactSha256 = digest,
                                            installedSha256 = digest,
                                            appQaRunId = "dq-req-1-android-1",
                                            deviceId = "pixel7",
                                            deviceName = "Pixel 7 AVD",
                                            osVersion = "Android 14",
                                            requiredTestIds = listOf("smoke.launch"),
                                            tests = listOf(QaTestResultDto("smoke.launch", "Launch", "PASS")),
                                            resultSha256 = "res1",
                                        ),
                                        artifacts = listOf(
                                            QaJobArtifactDto("art-1", "screenshot", "requests/req-1/android/1/art-1.png", digest, bytes.size.toLong()),
                                        ),
                                    ),
                                    QaAttemptDto(
                                        platform = "ios",
                                        attempt = 1,
                                        state = "reported",
                                        cause = "initial",
                                        result = QaJobResultDto(
                                            status = "BLOCKED",
                                            code = "device_unavailable",
                                            builtCommitSha = "7c1e4d9",
                                            artifactSha256 = "",
                                            installedSha256 = "",
                                            appQaRunId = "dq-req-1-ios-1",
                                            deviceId = "sim-1",
                                            deviceName = "iPhone 16 Sim",
                                            osVersion = "iOS 18.2",
                                            requiredTestIds = listOf("smoke.launch"),
                                            resultSha256 = "res2",
                                        ),
                                    ),
                                ),
                            ),
                        ),
                    ),
                )

            override suspend fun cancelQaAttempt(
                requestId: String,
                platform: String,
                attempt: Int,
                body: EmptyJsonBodyDto,
            ): Response<QaAttemptDto> = Response.success(
                QaAttemptDto(
                    platform = platform,
                    attempt = attempt,
                    state = "running",
                    cause = "initial",
                    cancelRequestedAt = "2026-11-27T02:00:00Z",
                ),
            )

            override suspend fun rerunQaPlatform(
                requestId: String,
                platform: String,
                body: EmptyJsonBodyDto,
            ): Response<QaAttemptDto> = Response.success(
                QaAttemptDto(
                    platform = platform,
                    attempt = 2,
                    state = "queued",
                    cause = "human_rerun",
                ),
            )

            override suspend fun downloadQaArtifact(
                requestId: String,
                platform: String,
                attempt: Int,
                artifactId: String,
            ): Response<ResponseBody> = Response.success(
                bytes.toResponseBody("image/png".toMediaType()),
                Headers.headersOf(
                    "Content-Type",
                    "image/png",
                    "X-Content-SHA256",
                    digest,
                ),
            )
        }

        val repo = QaRepositoryImpl(hostRepoWithScope("mobile:standard"), api)
        val requests = repo.listRequests(afRun = "run_91c4").getOrThrow()
        assertEquals(1, requests.size)
        val req = requests.single()
        assertEquals(QaOverallStatus.BLOCKED, req.overallVerdict)
        assertEquals(QaVerdict.PASS, req.attemptFor(QaPlatform.ANDROID, 1)?.result?.status)
        assertEquals(QaVerdict.BLOCKED, req.attemptFor(QaPlatform.IOS, 1)?.result?.status)

        val cancelled = repo.cancelAttempt("req-1", QaPlatform.ANDROID, 1).getOrThrow()
        assertEquals(QaJobState.RUNNING, cancelled.state)
        assertTrue(cancelled.isCancelInFlight)
        assertEquals("취소 요청됨 · 노드 오프라인", cancelled.cancelStatusLabel(nodeOnline = false))

        val rerun = repo.rerunPlatform("req-1", QaPlatform.IOS).getOrThrow()
        assertEquals(2, rerun.attempt)
        assertEquals(QaJobState.QUEUED, rerun.state)

        val artifact = QaArtifact("art-1", "screenshot", "requests/req-1/android/1/art-1.png", digest, bytes.size.toLong())
        val image = repo.downloadArtifact("req-1", QaPlatform.ANDROID, 1, artifact).getOrThrow()
        assertTrue(image.matchesRecorded)
        assertEquals(digest, image.sha256)

        val badArtifact = artifact.copy(sha256 = "0000000000000000")
        val badImage = repo.downloadArtifact("req-1", QaPlatform.ANDROID, 1, badArtifact).getOrThrow()
        assertFalse(badImage.matchesRecorded)
    }

    @Test
    fun qaResumeStorePreservesAfRunRequestIdAndAttemptAcrossReconnect() {
        val store = InMemoryQaResumeStore()
        val anchor = QaResumeAnchor(
            afRun = "run_91c4",
            requestId = "req-1",
            attempt = 2,
            platform = QaPlatform.ANDROID,
        )
        store.save(anchor)
        assertEquals(anchor, store.current.value)

        store.clear()
        assertEquals(null, store.current.value)
    }

    @Test
    fun deskMappersHandlesExitCode75AsRemoteUnreachable() {
        val outcome = DeskMappers.mapAfExit("run_91c4", 75, timedOut = false)
        assertFalse(outcome.accepted)
        assertFalse(outcome.awaitingSnapshot)
        assertEquals(AfExitCode.REMOTE_UNREACHABLE, outcome.exitCode)
        assertTrue(outcome.detail.contains("접수 여부 미확인"))
    }

    @Test
    fun decodesServerQaRequestWireJsonWithTestIdKeyAndNullableFields() {
        val rawServerJson = """
            {
              "requestId": "req-wire-1",
              "projectId": "proj-1",
              "afRun": "run_91c4",
              "cardKey": "card:#142",
              "afRequestId": null,
              "commitSha": "7c1e4d9",
              "suiteId": "af-mobile-smoke",
              "suiteVersion": "v4",
              "requiredPlatforms": ["android", "ios"],
              "payloadSha256": "c81b7f20ae44c81b7f20ae44c81b7f20ae44c81b7f20ae44c81b7f20ae44c81b",
              "state": "approved",
              "approvedBy": "mobile-human",
              "approvedAt": "2026-11-27T01:00:00Z",
              "isAfRunDone": false,
              "attempts": [
                {
                  "requestId": "req-wire-1",
                  "platform": "android",
                  "attempt": 1,
                  "state": "reported",
                  "cause": "initial",
                  "cancelRequestedAt": null,
                  "isAfRunDone": false,
                  "result": {
                    "status": "PASS",
                    "code": null,
                    "builtCommitSha": "7c1e4d9",
                    "artifactSha256": "aaaa",
                    "installedSha256": "aaaa",
                    "appQaRunId": "dq-req-wire-1-android-1",
                    "deviceId": "pixel7",
                    "deviceName": "Pixel 7 AVD",
                    "osVersion": "Android 14",
                    "requiredTestIds": ["smoke.launch"],
                    "tests": [
                      { "id": "smoke.launch", "status": "PASS", "durationMs": 420 }
                    ],
                    "failedStep": null,
                    "resultSha256": "bbbb",
                    "isAfRunDone": false
                  },
                  "artifacts": []
                },
                {
                  "requestId": "req-wire-1",
                  "platform": "ios",
                  "attempt": 1,
                  "state": "reported",
                  "cause": "initial",
                  "cancelRequestedAt": null,
                  "isAfRunDone": false,
                  "result": {
                    "status": "BLOCKED",
                    "code": "device_unavailable",
                    "builtCommitSha": "7c1e4d9",
                    "artifactSha256": null,
                    "installedSha256": null,
                    "appQaRunId": null,
                    "deviceId": null,
                    "deviceName": null,
                    "osVersion": null,
                    "requiredTestIds": ["smoke.launch"],
                    "tests": [],
                    "failedStep": null,
                    "resultSha256": "cccc",
                    "isAfRunDone": false
                  },
                  "artifacts": []
                }
              ]
            }
        """.trimIndent()
        val json = Json { ignoreUnknownKeys = true }
        val dto = json.decodeFromString(QaRequestDto.serializer(), rawServerJson)
        val mapped = DeskMappers.mapQaRequest(dto)
        assertEquals(QaOverallStatus.BLOCKED, mapped.overallVerdict)
        val androidRes = mapped.attemptFor(QaPlatform.ANDROID, 1)!!.result!!
        assertEquals(1, androidRes.passedRequiredCount)
        assertEquals("smoke.launch", androidRes.tests.single().testId)
        val iosRes = mapped.attemptFor(QaPlatform.IOS, 1)!!.result!!
        assertEquals(QaVerdict.BLOCKED, iosRes.status)
        assertEquals("", iosRes.artifactSha256)
        assertFalse(mapped.isAfRunDone)
    }

    @Test
    fun decodesAdditiveQaFieldsAndBindingChainFromWireJson() {
        val rawWire = """
            {
              "requestId": "req-wire-2",
              "projectId": "proj-1",
              "afRun": "run_91c4",
              "cardKey": "card:#142",
              "commitSha": "7c1e4d9",
              "suiteId": "af-mobile-smoke",
              "suiteVersion": "v4",
              "requiredPlatforms": ["android"],
              "payloadSha256": "c81b7f20ae44",
              "state": "approved",
              "participants": ["bot-coder", "bot-qa"],
              "requestedByBotId": "bot-coder",
              "botNote": "두 플랫폼 확인 부탁합니다.",
              "discardedAt": null,
              "nodeOnline": false,
              "attempts": [
                {
                  "requestId": "req-wire-2",
                  "platform": "android",
                  "attempt": 1,
                  "state": "reported",
                  "cause": "initial",
                  "reasonCode": "binding_mismatch",
                  "bindingChain": {
                    "approvedSha": "7c1e4d9",
                    "checkoutSha": "7c1e4d9",
                    "builtSha": "7c1e4d9",
                    "installedSha": "4b17ce0920aa",
                    "runId": "dq-req-wire-2-android-1",
                    "matched": false
                  },
                  "result": {
                    "status": "BLOCKED",
                    "code": "binding_mismatch",
                    "builtCommitSha": "7c1e4d9",
                    "artifactSha256": "90fe12a8c013",
                    "installedSha256": "4b17ce0920aa",
                    "appQaRunId": "dq-req-wire-2-android-1",
                    "requiredTestIds": ["smoke.launch"],
                    "tests": [],
                    "resultSha256": "res-wire-2"
                  },
                  "artifacts": []
                }
              ]
            }
        """.trimIndent()
        val json = Json { ignoreUnknownKeys = true }
        val dto = json.decodeFromString(QaRequestDto.serializer(), rawWire)
        val mapped = DeskMappers.mapQaRequest(dto)

        assertEquals(listOf("bot-coder", "bot-qa"), mapped.participants)
        assertEquals("bot-coder", mapped.requestedByBotId)
        assertEquals("두 플랫폼 확인 부탁합니다.", mapped.effectiveBotNote)
        assertEquals(false, mapped.nodeOnline)
        assertFalse(mapped.isDiscarded)
        assertTrue(mapped.involvesBot("bot-qa"))

        val attempt = mapped.attemptFor(QaPlatform.ANDROID, 1)!!
        assertEquals("binding_mismatch", attempt.reasonCode)
        assertEquals(QaBlockedReason.BINDING_MISMATCH, attempt.blockedReason())
        val chain = attempt.bindingChain!!
        assertEquals("7c1e4d9", chain.approvedSha)
        assertEquals("4b17ce0920aa", chain.installedSha)
        assertFalse(chain.matched)
    }

    @Test
    fun discardRequestSucceedsForStandardAndRejectsReadonlyAnd409() = runTest {
        var calls = 0
        val api = object : StubApiService() {
            override suspend fun discardQaRequest(
                requestId: String,
                body: EmptyJsonBodyDto,
            ): Response<QaRequestDto> {
                calls += 1
                return Response.success(
                    sampleRequestDto(state = "closed").copy(discardedAt = "2026-11-29T01:00:00Z"),
                )
            }
        }
        val standardRepo = QaRepositoryImpl(hostRepoWithScope("mobile:standard"), api)
        val discarded = standardRepo.discardRequest("req-1").getOrThrow()
        assertEquals(1, calls)
        assertEquals(QaRequestState.CLOSED, discarded.state)
        assertTrue(discarded.isDiscarded)

        val readonlyRepo = QaRepositoryImpl(hostRepoWithScope("mobile:readonly"), api)
        val readonlyDenied = readonlyRepo.discardRequest("req-1")
        assertTrue(readonlyDenied.isFailure)
        assertEquals(1, calls)
        assertTrue(readonlyDenied.exceptionOrNull()!!.message!!.contains("mobile_scope_denied"))

        val notDraftApi = object : StubApiService() {
            override suspend fun discardQaRequest(
                requestId: String,
                body: EmptyJsonBodyDto,
            ): Response<QaRequestDto> = Response.error(
                409,
                errorResponse(409, "qa_request_not_draft", "already approved"),
            )
        }
        val conflict = QaRepositoryImpl(hostRepoWithScope("mobile:standard"), notDraftApi).discardRequest("req-1")
        assertTrue(conflict.isFailure)
        assertTrue(conflict.exceptionOrNull()!!.message!!.contains("qa_request_not_draft"))
    }
}
