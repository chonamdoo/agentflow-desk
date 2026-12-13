package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.network.dto.BrokenExecutableDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateRecordDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupCheckDto
import com.agentflow.mobile.core.network.dto.SetupStatusResponseDto
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class UpdatesRepositoryImplTest {

    private fun jsonError(code: Int, body: String): okhttp3.ResponseBody =
        body.toResponseBody("application/json".toMediaType())

    @Test
    fun loadsServerUpdateAndThreeProviderClisSeparatingBrokenAndMissingAnd403MobileBlock() = runTest {
        val api = object : StubApiService() {
            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.12",
                        latest = "0.8.0",
                        updateAvailable = true,
                        enabled = true,
                        mode = "notify",
                        source = "source",
                        state = "idle",
                        command = "git pull && cargo build --release --manifest-path server-rs/Cargo.toml",
                    ),
                )

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checkedAt = "2026-12-13T01:00:00Z",
                        setupCompleted = true,
                        ready = false,
                        checks = listOf(
                            SetupCheckDto(
                                id = "claude",
                                label = "Claude Code",
                                state = "ok",
                                installed = true,
                                version = "1.0.21",
                                executablePath = "/opt/homebrew/bin/claude",
                                loggedIn = true,
                                message = "Claude Code가 준비되었습니다.",
                            ),
                            SetupCheckDto(
                                id = "codex",
                                label = "Codex CLI",
                                state = "error",
                                installed = false,
                                message = "Codex CLI가 설치되어 있지만 깨졌습니다",
                                broken = listOf(
                                    BrokenExecutableDto(
                                        path = "/usr/local/bin/codex",
                                        code = "future_unknown_code",
                                        reason = "없는 파일을 가리킵니다",
                                        target = "/opt/missing/codex",
                                    ),
                                ),
                            ),
                            SetupCheckDto(
                                id = "agy",
                                label = "Antigravity CLI",
                                state = "missing",
                                installed = false,
                                message = "Antigravity CLI가 설치되어 있지 않습니다.",
                            ),
                            SetupCheckDto(
                                id = "git",
                                label = "Git",
                                state = "ok",
                                installed = true,
                                version = "2.48.0",
                                message = "Git 2.48.0",
                            ),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                Response.error(
                    403,
                    jsonError(403, """{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"""),
                )
        }

        val repo = UpdatesRepositoryImpl(FakeHostRepository(), api)
        val overview = repo.loadOverview(refresh = true).getOrThrow()

        assertEquals("0.7.12", overview.serverUpdate?.currentVersion)
        assertEquals("0.8.0", overview.serverUpdate?.latestVersion)
        assertEquals(true, overview.serverUpdate?.updateAvailable)
        assertEquals(3, overview.providerCliTools.size)

        val claude = overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertEquals(CliInstallState.READY, claude.installState)
        assertTrue(claude.installed)
        assertEquals("1.0.21", claude.currentVersion)
        assertEquals(RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED, claude.remoteUpdateAccess)

        val codex = overview.providerCliTools.first { it.provider == CliProviderId.CODEX }
        assertEquals(CliInstallState.BROKEN, codex.installState)
        assertFalse(codex.installed)
        assertEquals(1, codex.brokenExecutables.size)
        assertEquals("future_unknown_code", codex.brokenExecutables.first().code)
        assertEquals("/opt/missing/codex", codex.brokenExecutables.first().target)
        assertEquals(RemoteUpdateAccess.DESKTOP_ONLY_BLOCKED, codex.remoteUpdateAccess)

        val agy = overview.providerCliTools.first { it.provider == CliProviderId.AGY }
        assertEquals(CliInstallState.MISSING, agy.installState)
        assertFalse(agy.installed)
        assertNull(agy.currentVersion)

        assertEquals(1, overview.systemCliTools.size)
        assertEquals("git", overview.systemCliTools.first().id)
        assertEquals("2.48.0", overview.systemCliTools.first().version)
    }

    @Test
    fun handles503CapabilityUnavailableAnd403ForbiddenOnRemoteInstall() = runTest {
        val api = object : StubApiService() {
            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> =
                Response.error(
                    503,
                    jsonError(503, """{"error":{"code":"capability_unavailable","capability":"app.self_update","reason":"disabled","message":"Capability disabled"}}"""),
                )

            override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> =
                Response.error(
                    503,
                    jsonError(503, """{"error":{"code":"capability_unavailable","capability":"app.self_update","reason":"disabled","message":"Capability disabled"}}"""),
                )

            override suspend fun rollbackServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> =
                Response.error(
                    503,
                    jsonError(503, """{"error":{"code":"capability_unavailable","capability":"app.self_update","reason":"disabled","message":"Capability disabled"}}"""),
                )

            override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> =
                if (providerId == "claude") {
                    Response.error(
                        403,
                        jsonError(403, """{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"""),
                    )
                } else {
                    Response.error(
                        503,
                        jsonError(503, """{"error":{"code":"capability_unavailable","capability":"providers.cli_update","reason":"disabled"}}"""),
                    )
                }
        }

        val repo = UpdatesRepositoryImpl(FakeHostRepository(), api)

        val installErr = repo.installServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, installErr.kind)
        assertEquals(503, installErr.httpStatus)
        assertEquals("app.self_update", installErr.capability)

        val restartErr = repo.restartServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, restartErr.kind)

        val rollbackErr = repo.rollbackServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, rollbackErr.kind)

        val claudeErr = repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE, claudeErr.kind)
        assertEquals(403, claudeErr.httpStatus)

        val codexErr = repo.triggerProviderCliUpdate(CliProviderId.CODEX).exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, codexErr.kind)
        assertEquals(503, codexErr.httpStatus)
    }

    @Test
    fun readOnlyScopeBlocksAllRemoteMutationsWithZeroHttpSideEffects() = runTest {
        var mutationCalls = 0
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = hostRepo.activeProfile.value!!.copy(scope = "mobile:readonly")

        val api = object : StubApiService() {
            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.12"))
            }

            override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.12"))
            }

            override suspend fun rollbackServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.12"))
            }

            override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ProviderCliUpdateStatusDto(provider = providerId, installed = true))
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo, api)
        val results = listOf(
            repo.installServerUpdate(),
            repo.restartServerUpdate(),
            repo.rollbackServerUpdate(),
            repo.triggerProviderCliUpdate(CliProviderId.CLAUDE),
            repo.triggerProviderCliUpdate(CliProviderId.CODEX),
            repo.triggerProviderCliUpdate(CliProviderId.AGY),
        )

        results.forEach { res ->
            val err = res.exceptionOrNull() as UpdateActionException
            assertEquals(UpdateActionFailureKind.READ_ONLY_SCOPE, err.kind)
            assertEquals(403, err.httpStatus)
        }
        assertEquals(0, mutationCalls)
    }

    @Test
    fun mapsDeferAndGuardErrorsAndPreservesFailedUpdateBeforeVersion() = runTest {
        val errorResponses = ArrayDeque(
            listOf(
                409 to """{"error":{"code":"provider_update_deferred","message":"deferred","deferReason":"af_run_active"}}""",
                409 to """{"error":{"code":"provider_update_deferred","message":"deferred","deferReason":"provider_turn_running"}}""",
                409 to """{"error":{"code":"host_boot_hold","message":"boot hold"}}""",
                403 to """{"error":{"code":"estop_active","message":"estop active"}}""",
                409 to """{"error":{"code":"provider_disabled","message":"disabled"}}""",
                409 to """{"error":{"code":"provider_not_installed","message":"missing"}}""",
                409 to """{"error":{"code":"provider_update_in_progress","message":"in progress"}}""",
            ),
        )
        val api = object : StubApiService() {
            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.12",
                        target = "0.8.0",
                        state = "failed",
                        installError = "checksum verification failed",
                    ),
                )

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude Code", state = "ok", installed = true, version = "1.0.21"),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                if (providerId == "claude") {
                    Response.success(
                        ProviderCliUpdateStatusDto(
                            provider = "claude",
                            installed = true,
                            currentVersion = "1.0.21",
                            latestVersion = null,
                            newVersionAvailable = null,
                            state = "idle",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T00:00:00Z",
                                finishedAt = "2026-12-13T00:01:00Z",
                                outcome = "failed",
                                beforeVersion = "1.0.21",
                                afterVersion = null,
                                exitCode = 1,
                                detail = "verification failed",
                            ),
                            afReinstallNeeded = false,
                        ),
                    )
                } else {
                    Response.error(
                        503,
                        jsonError(503, """{"error":{"code":"capability_unavailable","capability":"providers.cli_update","reason":"disabled"}}"""),
                    )
                }

            override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> {
                val (status, json) = errorResponses.removeFirst()
                return Response.error(status, jsonError(status, json))
            }
        }

        val repo = UpdatesRepositoryImpl(FakeHostRepository(), api)
        val overview = repo.loadOverview().getOrThrow()
        assertEquals("0.7.12", overview.serverUpdate?.preservedVersionAfterFailure)

        val claude = overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertEquals(CliUpdateOutcome.FAILED, claude.lastUpdate?.outcome)
        assertEquals("1.0.21", claude.preservedVersionAfterFailure)
        assertEquals(RemoteUpdateAccess.AVAILABLE, claude.remoteUpdateAccess)

        val codex = overview.providerCliTools.first { it.provider == CliProviderId.CODEX }
        assertEquals(RemoteUpdateAccess.CAPABILITY_UNAVAILABLE, codex.remoteUpdateAccess)

        val afDefer = repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.UPDATE_DEFERRED, afDefer.kind)
        assertEquals("af_run_active", afDefer.deferReason)

        val turnDefer = repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.UPDATE_DEFERRED, turnDefer.kind)
        assertEquals("provider_turn_running", turnDefer.deferReason)

        assertEquals(UpdateActionFailureKind.HOST_BOOT_HOLD, (repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException).kind)
        assertEquals(UpdateActionFailureKind.ESTOP_ACTIVE, (repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException).kind)
        assertEquals(UpdateActionFailureKind.PROVIDER_DISABLED, (repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException).kind)
        assertEquals(UpdateActionFailureKind.PROVIDER_NOT_INSTALLED, (repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException).kind)
        assertEquals(UpdateActionFailureKind.UPDATE_IN_PROGRESS, (repo.triggerProviderCliUpdate(CliProviderId.CLAUDE).exceptionOrNull() as UpdateActionException).kind)
    }

    @Test
    fun revoked401AndOfflineProduceZeroMutationSideEffects() = runTest {
        var httpCalls = 0
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = null
        val api = object : StubApiService() {
            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> {
                httpCalls += 1
                return Response.error(401, jsonError(401, """{"error":{"code":"unauthorized","message":"Revoked"}}"""))
            }

            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> {
                httpCalls += 1
                throw IOException("offline")
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo, api)
        assertTrue(repo.loadOverview().exceptionOrNull() is HostNotConnectedException)
        assertTrue(repo.installServerUpdate().exceptionOrNull() is HostNotConnectedException)
        assertEquals(0, httpCalls)

        hostRepo.activeProfile.value = hostRepo.profiles.value.first()
        assertTrue(repo.loadOverview().exceptionOrNull() is UnauthorizedSessionException)
        val offlineErr = repo.installServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.OFFLINE, offlineErr.kind)
    }
}
