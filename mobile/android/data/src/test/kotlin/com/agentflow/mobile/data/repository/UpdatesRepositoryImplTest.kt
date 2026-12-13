package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliProviderId
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.network.dto.BotsStatusDto
import com.agentflow.mobile.core.network.dto.BrokenExecutableDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateRecordDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupCheckDto
import com.agentflow.mobile.core.network.dto.SetupStatusResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class UpdatesRepositoryImplTest {

    private fun jsonError(body: String): okhttp3.ResponseBody =
        body.toResponseBody("application/json".toMediaType())

    private fun realServerCapabilitiesSnapshot(
        appSelfUpdateState: String = "unavailable",
        appSelfUpdateReason: String? = "disabled",
        cliUpdateState: String = "available",
        schema: Int = 1,
        hostMode: String = "normal",
    ) = SnapshotResponseDto(
        serverVersion = "0.7.14",
        hostMode = hostMode,
        capabilities = CapabilitiesSnapshotDto(
            schema = schema,
            items = mapOf(
                "app.self_update" to CapabilityEntryDto(state = appSelfUpdateState, reason = appSelfUpdateReason),
                "providers.cli_update" to CapabilityEntryDto(state = cliUpdateState),
            ),
        ),
    )

    @Test
    fun loadsCapabilitiesFromSnapshotAndSeparatesBrokenMissingAnd403MobileBlock() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot())

            override suspend fun getBotsStatus(): Response<BotsStatusDto> =
                Response.success(BotsStatusDto(estop = false))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.14",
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
                    jsonError("""{"error":{"code":"forbidden","message":"This endpoint is not permitted for this mobile session."}}"""),
                )
        }

        val repo = UpdatesRepositoryImpl(FakeHostRepository(), api)
        val overview = repo.loadOverview(refresh = true).getOrThrow()

        assertEquals(CapabilityAvailability.UNAVAILABLE, overview.appSelfUpdateCapability.availability)
        assertEquals(CapabilityAvailability.AVAILABLE, overview.providersCliUpdateCapability.availability)
        assertEquals("0.7.14", overview.serverUpdate?.currentVersion)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, overview.serverUpdate?.remoteInstallBlockedReason)
        assertEquals(3, overview.providerCliTools.size)
        assertFalse(overview.hasPartialOrLoadError)

        val claude = overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertEquals(CliInstallState.READY, claude.installState)
        assertTrue(claude.isCurrentlyRunnable)
        assertEquals("1.0.21", claude.currentVersion)
        assertEquals(RemoteUpdateAccess.SERVER_FORBIDDEN_403, claude.remoteUpdateAccess)

        val codex = overview.providerCliTools.first { it.provider == CliProviderId.CODEX }
        assertEquals(CliInstallState.BROKEN, codex.installState)
        assertFalse(codex.isCurrentlyRunnable)
        assertNull(codex.currentVersion)
        assertEquals(1, codex.brokenExecutables.size)
        assertEquals("future_unknown_code", codex.brokenExecutables.first().code)
        assertEquals(RemoteUpdateAccess.SERVER_FORBIDDEN_403, codex.remoteUpdateAccess)

        val agy = overview.providerCliTools.first { it.provider == CliProviderId.AGY }
        assertEquals(CliInstallState.MISSING, agy.installState)
        assertFalse(agy.isCurrentlyRunnable)
        assertNull(agy.currentVersion)

        assertEquals(1, overview.systemCliTools.size)
        assertEquals("git", overview.systemCliTools.first().id)
    }

    @Test
    fun setupInstalledTrueConflictingWithCliInstalledFalseOrBlankVersionSeparatesObservedFromPreserved() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude Code", state = "ok", installed = true, version = "1.0.21"),
                            SetupCheckDto(id = "codex", label = "Codex CLI", state = "ok", installed = true, version = "0.44.0"),
                            SetupCheckDto(
                                id = "agy",
                                label = "Antigravity CLI",
                                state = "error",
                                installed = false,
                                version = null,
                                broken = listOf(
                                    BrokenExecutableDto(
                                        path = "/usr/local/bin/agy",
                                        code = "dangling_link",
                                        reason = "없는 파일을 가리킵니다",
                                        target = "/opt/missing/agy",
                                    ),
                                ),
                            ),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                when (providerId) {
                    "claude" -> Response.success(
                        ProviderCliUpdateStatusDto(
                            provider = "claude",
                            installed = false,
                            currentVersion = null,
                            state = "idle",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T00:00:00Z",
                                finishedAt = "2026-12-13T00:01:00Z",
                                outcome = "failed",
                                beforeVersion = "1.0.21",
                                afterVersion = null,
                                exitCode = 1,
                                detail = "conflict: installed=false",
                            ),
                        ),
                    )
                    "codex" -> Response.success(
                        ProviderCliUpdateStatusDto(
                            provider = "codex",
                            installed = true,
                            currentVersion = "",
                            state = "idle",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T00:00:00Z",
                                finishedAt = "2026-12-13T00:01:00Z",
                                outcome = "failed",
                                beforeVersion = "0.44.0",
                                afterVersion = null,
                                exitCode = 1,
                                detail = "blank current version",
                            ),
                        ),
                    )
                    else -> Response.success(
                        ProviderCliUpdateStatusDto(
                            provider = "agy",
                            installed = false,
                            currentVersion = null,
                            state = "idle",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T00:00:00Z",
                                finishedAt = "2026-12-13T00:01:00Z",
                                outcome = "failed",
                                beforeVersion = "0.2.0",
                                afterVersion = null,
                                exitCode = 1,
                                detail = "broken after failure",
                            ),
                        ),
                    )
                }
        }

        val repo = UpdatesRepositoryImpl(FakeHostRepository(), api)
        val overview = repo.loadOverview().getOrThrow()

        val claude = overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertFalse(claude.installed)
        assertFalse(claude.isCurrentlyRunnable)
        assertEquals(CliInstallState.UNKNOWN, claude.installState)
        assertNull(claude.currentVersion)
        assertEquals("1.0.21", claude.previousObservedVersion)
        assertNull(claude.preservedVersionAfterFailure)
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, claude.remoteUpdateAccess)

        val codex = overview.providerCliTools.first { it.provider == CliProviderId.CODEX }
        assertTrue(codex.installed)
        assertNull(codex.currentVersion)
        assertEquals("0.44.0", codex.previousObservedVersion)
        assertNull(codex.preservedVersionAfterFailure)

        val agy = overview.providerCliTools.first { it.provider == CliProviderId.AGY }
        assertFalse(agy.installed)
        assertEquals(CliInstallState.BROKEN, agy.installState)
        assertNull(agy.currentVersion)
        assertNull(agy.preservedVersionAfterFailure)
    }

    @Test
    fun readOnlyScopePreservesCliProbeErrorAndDistinguishesHttp403FromPolicyBlock() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = hostRepo.activeProfile.value!!.copy(scope = "mobile:readonly")

        val readOnlyApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude Code", state = "ok", installed = true, version = "1.0.21"),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                when (providerId) {
                    "claude" -> throw IOException("cli probe timeout")
                    "codex" -> Response.error(403, jsonError("""{"error":{"code":"forbidden","message":"denied"}}"""))
                    else -> Response.error(500, jsonError("""{"error":{"code":"internal","message":"server error"}}"""))
                }
        }

        val readOnlyRepo = UpdatesRepositoryImpl(hostRepo, readOnlyApi)
        val readOnlyOverview = readOnlyRepo.loadOverview().getOrThrow()
        assertTrue(readOnlyOverview.hasPartialOrLoadError)

        val claudeRo = readOnlyOverview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }
        assertEquals(RemoteUpdateAccess.READ_ONLY_BLOCKED, claudeRo.remoteUpdateAccess)
        assertNotNull(claudeRo.probeError)

        val codexRo = readOnlyOverview.providerCliTools.first { it.provider == CliProviderId.CODEX }
        assertEquals(RemoteUpdateAccess.READ_ONLY_BLOCKED, codexRo.remoteUpdateAccess)
        assertNull(codexRo.probeError)

        val agyRo = readOnlyOverview.providerCliTools.first { it.provider == CliProviderId.AGY }
        assertEquals(RemoteUpdateAccess.READ_ONLY_BLOCKED, agyRo.remoteUpdateAccess)
        assertNotNull(agyRo.probeError)

        hostRepo.activeProfile.value = hostRepo.activeProfile.value!!.copy(scope = "mobile:standard")
        val stdApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(SetupStatusResponseDto())

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                if (providerId == "claude") {
                    Response.error(403, jsonError("""{"error":{"code":"forbidden","message":"denied"}}"""))
                } else {
                    Response.success(ProviderCliUpdateStatusDto(provider = providerId, installed = true, currentVersion = "0.1.0"))
                }
        }

        val stdOverview = UpdatesRepositoryImpl(hostRepo, stdApi).loadOverview().getOrThrow()
        assertEquals(
            RemoteUpdateAccess.SERVER_FORBIDDEN_403,
            stdOverview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }.remoteUpdateAccess,
        )
        assertEquals(
            RemoteUpdateAccess.MOBILE_POLICY_BLOCKED,
            stdOverview.providerCliTools.first { it.provider == CliProviderId.CODEX }.remoteUpdateAccess,
        )
    }

    @Test
    fun distinguishesCapabilityUnavailableCodeFromGeneric503AndFailClosesUnknownSchema() = runTest {
        val hostRepo = FakeHostRepository()
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot(schema = 99))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude Code", state = "ok", installed = true, version = "1.0.21"),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                when (providerId) {
                    "claude" -> Response.error(
                        503,
                        jsonError("""{"error":{"code":"upstream_overloaded","message":"temporary overload"}}"""),
                    )
                    "codex" -> Response.error(
                        501,
                        jsonError("""{"error":{"code":"capability_unavailable","capability":"providers.cli_update","reason":"not_built"}}"""),
                    )
                    else -> Response.success(
                        ProviderCliUpdateStatusDto(provider = providerId, installed = true, currentVersion = "0.1.0"),
                    )
                }

            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> =
                Response.error(
                    503,
                    jsonError("""{"error":{"code":"service_overloaded","message":"temporary 503"}}"""),
                )

            override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> =
                Response.error(
                    501,
                    jsonError("""{"error":{"code":"capability_unavailable","capability":"app.self_update","reason":"not_built"}}"""),
                )

            override suspend fun rollbackServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> =
                Response.error(
                    503,
                    jsonError("""{"error":{"code":"capability_unavailable","capability":"app.self_update","reason":"disabled"}}"""),
                )
        }

        val repo = UpdatesRepositoryImpl(hostRepo, api)
        val overview = repo.loadOverview().getOrThrow()
        assertEquals(CapabilityAvailability.UNKNOWN, overview.appSelfUpdateCapability.availability)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_UNKNOWN, overview.serverUpdate?.remoteInstallBlockedReason)
        assertEquals(RemoteUpdateAccess.CAPABILITY_UNKNOWN, overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }.remoteUpdateAccess)
        assertNotNull(overview.providerCliTools.first { it.provider == CliProviderId.CLAUDE }.probeError)
        assertEquals(RemoteUpdateAccess.CAPABILITY_UNAVAILABLE, overview.providerCliTools.first { it.provider == CliProviderId.CODEX }.remoteUpdateAccess)
        assertEquals(RemoteUpdateAccess.CAPABILITY_UNKNOWN, overview.providerCliTools.first { it.provider == CliProviderId.AGY }.remoteUpdateAccess)

        val generic503 = repo.installServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.SERVER_ERROR, generic503.kind)
        assertEquals(503, generic503.httpStatus)

        val cap501 = repo.restartServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, cap501.kind)
        assertEquals(501, cap501.httpStatus)
        assertEquals("not_built", cap501.reason)

        val cap503 = repo.rollbackServerUpdate().exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, cap503.kind)
        assertEquals(503, cap503.httpStatus)
    }

    @Test
    fun totalOfflineFailureReturnsFailureWhilePartialFailureSurfacesExplicitError() = runTest {
        val offlineApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> = throw IOException("offline")
            override suspend fun getBotsStatus(): Response<BotsStatusDto> = throw IOException("offline")
            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> = throw IOException("offline")
            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> = throw IOException("offline")
            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> = throw IOException("offline")
        }
        val offlineRepo = UpdatesRepositoryImpl(FakeHostRepository(), offlineApi)
        val offlineErr = offlineRepo.loadOverview(refresh = true).exceptionOrNull() as UpdateActionException
        assertEquals(UpdateActionFailureKind.OFFLINE, offlineErr.kind)

        val partialApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                throw IOException("setup timeout")

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                Response.error(403, jsonError("""{"error":{"code":"forbidden","message":"denied"}}"""))
        }
        val partialRepo = UpdatesRepositoryImpl(FakeHostRepository(), partialApi)
        val partial = partialRepo.loadOverview(refresh = true).getOrThrow()
        assertTrue(partial.hasPartialOrLoadError)
        assertNotNull(partial.setupError)
        assertEquals(CliInstallState.UNKNOWN, partial.providerCliTools.first { it.provider == CliProviderId.CLAUDE }.installState)
    }

    @Test
    fun readOnlyScopeBlocksAllRemoteMutationsWithZeroHttpSideEffects() = runTest {
        var mutationCalls = 0
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = hostRepo.activeProfile.value!!.copy(scope = "mobile:readonly")

        val api = object : StubApiService() {
            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.14"))
            }

            override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.14"))
            }

            override suspend fun rollbackServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return Response.success(ServerUpdateStatusDto(current = "0.7.14"))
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
    fun mapsDeferAndGuardErrorsAndPreservesVerifiedMatchingBeforeVersion() = runTest {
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
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = hostRepo.activeProfile.value!!.copy(scope = "desktop:owner")
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(realServerCapabilitiesSnapshot())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.14",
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
                        ),
                    )
                } else {
                    Response.error(
                        503,
                        jsonError("""{"error":{"code":"capability_unavailable","capability":"providers.cli_update","reason":"disabled"}}"""),
                    )
                }

            override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> {
                val (status, json) = errorResponses.removeFirst()
                return Response.error(status, jsonError(json))
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo, api)
        val overview = repo.loadOverview().getOrThrow()
        assertEquals("0.7.14", overview.serverUpdate?.preservedVersionAfterFailure)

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
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                httpCalls += 1
                return Response.error(401, jsonError("""{"error":{"code":"unauthorized","message":"Revoked"}}"""))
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
