package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.CliPostUpdateCheckStatus
import com.agentflow.mobile.core.model.CliUpdateCheckStatus
import com.agentflow.mobile.core.model.CliUpdateOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.RemoteUpdateAccess
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.UpdateActionException
import com.agentflow.mobile.core.model.UpdateActionFailureKind
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import com.agentflow.mobile.core.network.dto.BrokenExecutableDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.MobileCliUpdateSummaryItemDto
import com.agentflow.mobile.core.network.dto.ProviderCliAutoUpdateDto
import com.agentflow.mobile.core.network.dto.ProviderCliPostUpdateCheckDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateRecordDto
import com.agentflow.mobile.core.network.dto.ProviderCliUpdateStatusDto
import com.agentflow.mobile.core.network.dto.ServerInstalledVersionDto
import com.agentflow.mobile.core.network.dto.ServerUpdateInstallRequestDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupCheckDto
import com.agentflow.mobile.core.network.dto.SetupStatusResponseDto
import com.agentflow.mobile.core.network.dto.SetupWarningDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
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

    private fun jsonError(status: Int, body: String): Response<ServerUpdateStatusDto> =
        Response.error(status, body.toResponseBody("application/json".toMediaType()))

    private fun cliJsonError(status: Int, body: String): Response<ProviderCliUpdateStatusDto> =
        Response.error(status, body.toResponseBody("application/json".toMediaType()))

    private fun setupJsonError(status: Int, body: String): Response<SetupStatusResponseDto> =
        Response.error(status, body.toResponseBody("application/json".toMediaType()))

    private fun snapshotWithCapabilities(
        appSelfUpdate: String = "unavailable",
        appReason: String? = "disabled",
        cliUpdate: String = "available",
        hostMode: String? = "normal",
        schema: Int = 1,
    ): SnapshotResponseDto = SnapshotResponseDto(
        serverVersion = "0.7.14",
        hostMode = hostMode,
        providers = testProviderDescriptors,
        capabilities = CapabilitiesSnapshotDto(
            schema = schema,
            items = mapOf(
                "app.self_update" to CapabilityEntryDto(state = appSelfUpdate, reason = appReason),
                "providers.cli_update" to CapabilityEntryDto(state = cliUpdate),
            ),
        ),
    )

    private fun hostRepo(scope: String = "mobile:standard"): FakeHostRepository {
        val repo = FakeHostRepository()
        repo.activeProfile.value = HostProfile(
            id = "host-1",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scope,
            isActive = true,
        )
        return repo
    }

    @Test
    fun loadsCapabilitiesFromSnapshotAndSeparatesBrokenMissingAnd403MobileBlock() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities())

            override suspend fun getBotsStatus() = Response.success(
                com.agentflow.mobile.core.network.dto.BotsStatusDto(estop = false),
            )

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.14",
                        latest = "0.7.15",
                        updateAvailable = true,
                        available = true,
                        enabled = true,
                        mode = "notify",
                        source = "packaged",
                        state = "idle",
                        command = "curl -fsSL https://example.test/install.sh | sh",
                        installed = listOf(
                            ServerInstalledVersionDto("0.7.14", current = true, valid = true),
                        ),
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
                                label = "Claude CLI",
                                state = "ok",
                                installed = true,
                                version = "1.0.21",
                                executablePath = "/opt/homebrew/bin/claude",
                                loggedIn = true,
                            ),
                            SetupCheckDto(
                                id = "codex",
                                label = "Codex CLI",
                                state = "missing",
                                installed = false,
                                version = null,
                                message = "dangling symlink",
                                broken = listOf(
                                    BrokenExecutableDto(
                                        path = "/opt/homebrew/bin/codex",
                                        code = "dangling_link",
                                        reason = "broken symlink target",
                                        target = "/missing/codex",
                                    ),
                                ),
                            ),
                            SetupCheckDto(
                                id = "agy",
                                label = "Antigravity CLI",
                                state = "missing",
                                installed = false,
                                message = "not installed",
                            ),
                            SetupCheckDto(
                                id = "af",
                                label = "af",
                                state = "ok",
                                installed = true,
                                version = "0.4.2",
                            ),
                        ),
                        warnings = listOf(SetupWarningDto(id = "codex-broken", message = "codex shim broken")),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                error("mobile scope must not call /api/providers/$providerId/update")
        }

        val repo = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api)
        val result = repo.loadOverview(refresh = true)
        assertTrue(result.isSuccess)
        val overview = result.getOrThrow()

        assertEquals(CapabilityAvailability.UNAVAILABLE, overview.appSelfUpdateCapability.availability)
        assertEquals(CapabilityAvailability.AVAILABLE, overview.providersCliUpdateCapability.availability)
        assertEquals("0.7.14", overview.serverUpdate?.currentVersion)
        assertEquals("0.7.14", overview.serverHealthyCache?.version)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_DISABLED, overview.serverUpdate?.remoteInstallBlockedReason)
        assertEquals(3, overview.providerCliTools.size)
        assertEquals(1, overview.systemCliTools.size)

        val claude = overview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(CliInstallState.READY, claude.installState)
        assertTrue(claude.isCurrentlyRunnable)
        assertEquals("1.0.21", claude.currentVersion)
        assertEquals("1.0.21", claude.lastHealthyCache?.version)
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, claude.remoteUpdateAccess)
        assertEquals(CliUpdateCheckStatus.CHECK_ON_HOST, claude.checkStatus)
        assertNull(claude.executablePath)
        assertNull(claude.probeHttpStatus)
        assertNull(claude.probeError)

        val codex = overview.providerCliTools.first { it.provider == ProviderId("codex") }
        assertEquals(CliInstallState.BROKEN, codex.installState)
        assertFalse(codex.isCurrentlyRunnable)
        assertTrue(codex.isConfirmedUnrunnable)
        assertNull(codex.currentVersion)
        assertNull(codex.lastHealthyCache)
        assertEquals(1, codex.brokenExecutables.size)
        assertEquals("dangling_link", codex.brokenExecutables.first().code)

        val agy = overview.providerCliTools.first { it.provider == ProviderId("agy") }
        assertEquals(CliInstallState.MISSING, agy.installState)
        assertFalse(agy.isCurrentlyRunnable)
        assertTrue(agy.isConfirmedUnrunnable)
        assertNull(agy.currentVersion)
        assertNull(agy.lastHealthyCache)
    }

    @Test
    fun setupInstalledTrueConflictingWithCliInstalledFalseOrBlankVersionSeparatesObservedFromPreserved() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(appSelfUpdate = "available", cliUpdate = "available"))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14", latest = "0.7.14", updateAvailable = false))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checkedAt = "2026-12-13T02:10:00Z",
                        ready = true,
                        checks = listOf(
                            SetupCheckDto(
                                id = "claude",
                                label = "Claude CLI",
                                state = "ok",
                                installed = true,
                                version = "1.0.21",
                            ),
                            SetupCheckDto(
                                id = "codex",
                                label = "Codex CLI",
                                state = "ok",
                                installed = true,
                                version = "0.42.0",
                            ),
                            SetupCheckDto(
                                id = "agy",
                                label = "Antigravity CLI",
                                state = "ok",
                                installed = true,
                                version = "0.9.0",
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
                            latestVersion = "1.0.25",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T02:00:00Z",
                                finishedAt = "2026-12-13T02:00:10Z",
                                outcome = "failed",
                                beforeVersion = "1.0.21",
                                afterVersion = null,
                                exitCode = 1,
                                detail = "binary missing after update",
                            ),
                        ),
                    )
                    "codex" -> Response.success(
                        ProviderCliUpdateStatusDto(
                            provider = "codex",
                            installed = true,
                            currentVersion = "   ",
                            latestVersion = "0.43.0",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T02:00:00Z",
                                finishedAt = "2026-12-13T02:00:10Z",
                                outcome = "failed",
                                beforeVersion = "0.42.0",
                                afterVersion = null,
                                exitCode = 1,
                                detail = "version probe blank",
                            ),
                        ),
                    )
                    else -> Response.success(
                        ProviderCliUpdateStatusDto(
                            provider = "agy",
                            installed = true,
                            currentVersion = "0.9.0",
                            latestVersion = "0.9.1",
                            lastUpdate = ProviderCliUpdateRecordDto(
                                startedAt = "2026-12-13T02:00:00Z",
                                finishedAt = "2026-12-13T02:00:10Z",
                                outcome = "failed",
                                beforeVersion = "0.9.0",
                                afterVersion = "0.9.0",
                                exitCode = 1,
                                detail = "checksum mismatch",
                            ),
                        ),
                    )
                }
        }

        val claude = UpdatesMapper.mapProviderCliTool(
            provider = ProviderId("claude"),
            providerName = "Claude",
            scope = "desktop:owner",
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = SetupCheckDto(id = "claude", label = "Claude CLI", state = "ok", installed = true, version = "1.0.21"),
            updateDto = ProviderCliUpdateStatusDto(
                provider = "claude",
                installed = false,
                currentVersion = null,
                latestVersion = "1.0.25",
                lastUpdate = ProviderCliUpdateRecordDto(
                    startedAt = "2026-12-13T02:00:00Z",
                    finishedAt = "2026-12-13T02:00:10Z",
                    outcome = "failed",
                    beforeVersion = "1.0.21",
                    afterVersion = null,
                    exitCode = 1,
                    detail = "binary missing after update",
                ),
            ),
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
        )
        assertFalse(claude.installed)
        assertEquals(CliInstallState.MISSING, claude.installState)
        assertFalse(claude.isCurrentlyRunnable)
        assertNull(claude.currentVersion)
        assertEquals("1.0.21", claude.unconfirmedObservedVersion)
        assertNull(claude.lastHealthyCache)
        assertNull(claude.preservedVersionAfterFailure)

        val codex = UpdatesMapper.mapProviderCliTool(
            provider = ProviderId("codex"),
            providerName = "Codex",
            scope = "desktop:owner",
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = SetupCheckDto(id = "codex", label = "Codex CLI", state = "ok", installed = true, version = "0.42.0"),
            updateDto = ProviderCliUpdateStatusDto(
                provider = "codex",
                installed = true,
                currentVersion = "   ",
                latestVersion = "0.43.0",
                lastUpdate = ProviderCliUpdateRecordDto(
                    startedAt = "2026-12-13T02:00:00Z",
                    finishedAt = "2026-12-13T02:00:10Z",
                    outcome = "failed",
                    beforeVersion = "0.42.0",
                    afterVersion = null,
                    exitCode = 1,
                    detail = "version probe blank",
                ),
            ),
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
        )
        assertTrue(codex.isCurrentlyRunnable)
        assertNull(codex.currentVersion)
        assertEquals("0.42.0", codex.unconfirmedObservedVersion)
        assertNull(codex.preservedVersionAfterFailure)

        val agy = UpdatesMapper.mapProviderCliTool(
            provider = ProviderId("agy"),
            providerName = "Antigravity",
            scope = "desktop:owner",
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = SetupCheckDto(id = "agy", label = "Antigravity CLI", state = "ok", installed = true, version = "0.9.0"),
            updateDto = ProviderCliUpdateStatusDto(
                provider = "agy",
                installed = true,
                currentVersion = "0.9.0",
                latestVersion = "0.9.1",
                lastUpdate = ProviderCliUpdateRecordDto(
                    startedAt = "2026-12-13T02:00:00Z",
                    finishedAt = "2026-12-13T02:00:10Z",
                    outcome = "failed",
                    beforeVersion = "0.9.0",
                    afterVersion = "0.9.0",
                    exitCode = 1,
                    detail = "checksum mismatch",
                ),
            ),
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
        )
        assertTrue(agy.isCurrentlyRunnable)
        assertEquals("0.9.0", agy.currentVersion)
        assertEquals("0.9.0", agy.preservedVersionAfterFailure)
    }

    @Test
    fun setupFailureWithCliInstalledFalseReportsMissingAndNeverReady() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(appSelfUpdate = "available", cliUpdate = "available"))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14", latest = "0.7.14", updateAvailable = false))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                setupJsonError(500, """{"error":{"code":"setup_failed","message":"setup probe failed"}}""")

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                error("android must never call /api/providers/$providerId/update regardless of scope")
        }

        val repo = UpdatesRepositoryImpl(hostRepo("desktop:attach"), api)
        val overview = repo.loadOverview(refresh = true).getOrThrow()

        assertNotNull(overview.setupError)
        assertTrue(overview.providerCliTools.all { it.installState == CliInstallState.UNKNOWN })
        assertTrue(overview.providerCliTools.all { it.checkStatus == CliUpdateCheckStatus.CHECK_ON_HOST })
        assertTrue(overview.providerCliTools.all { it.executablePath == null })
    }

    @Test
    fun readOnlyScopeUsesCachedUpdatesReadAndPreservesCliProbeErrorAndDistinguishes403And409FromPolicyBlock() = runTest {
        var seenUpdatesRefreshParam: Int? = 99
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(appSelfUpdate = "available", cliUpdate = "available"))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> {
                seenUpdatesRefreshParam = refresh
                return Response.success(ServerUpdateStatusDto(current = "0.7.14", latest = "0.7.15", updateAvailable = true))
            }

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checkedAt = "2026-12-13T02:10:00Z",
                        ready = true,
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude CLI", state = "ok", installed = true, version = "1.0.21"),
                            SetupCheckDto(id = "codex", label = "Codex CLI", state = "ok", installed = true, version = "0.42.0"),
                            SetupCheckDto(id = "agy", label = "Antigravity CLI", state = "ok", installed = true, version = "0.9.0"),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                when (providerId) {
                    "claude" -> throw IOException("cli probe offline")
                    "codex" -> cliJsonError(409, """{"error":{"code":"host_boot_hold","message":"boot hold"}}""")
                    else -> cliJsonError(403, """{"error":{"code":"forbidden","message":"forbidden"}}""")
                }
        }

        val readOnlyOverview = UpdatesRepositoryImpl(hostRepo("mobile:readonly"), api).loadOverview(refresh = true).getOrThrow()
        assertNull(seenUpdatesRefreshParam)
        val roClaude = readOnlyOverview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(RemoteUpdateAccess.READ_ONLY_BLOCKED, roClaude.remoteUpdateAccess)
        assertEquals(CliUpdateCheckStatus.CHECK_ON_HOST, roClaude.checkStatus)
        assertNull(roClaude.probeError)
        val roCodex = readOnlyOverview.providerCliTools.first { it.provider == ProviderId("codex") }
        assertEquals(RemoteUpdateAccess.READ_ONLY_BLOCKED, roCodex.remoteUpdateAccess)
        assertNull(roCodex.probeHttpStatus)

        val nonMobileApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(appSelfUpdate = "available", cliUpdate = "available"))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14", latest = "0.7.15", updateAvailable = true))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checkedAt = "2026-12-13T02:10:00Z",
                        ready = true,
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude CLI", state = "ok", installed = true, version = "1.0.21"),
                            SetupCheckDto(id = "codex", label = "Codex CLI", state = "ok", installed = true, version = "0.42.0"),
                            SetupCheckDto(id = "agy", label = "Antigravity CLI", state = "ok", installed = true, version = "0.9.0"),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                error("android must never call /api/providers/$providerId/update regardless of scope")
        }
        val attachOverview = UpdatesRepositoryImpl(hostRepo("desktop:attach"), nonMobileApi).loadOverview(refresh = false).getOrThrow()
        assertTrue(attachOverview.providerCliTools.all { it.checkStatus == CliUpdateCheckStatus.CHECK_ON_HOST })
        assertTrue(attachOverview.providerCliTools.all { it.executablePath == null })
    }

    @Test
    fun distinguishesCapabilityUnavailableCodeFromGeneric503AndFailClosesUnknownSchemaAndCheckError() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(schema = 99))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.14",
                        latest = "0.7.15",
                        updateAvailable = true,
                        available = true,
                        error = "update feed unreachable",
                    ),
                )

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(SetupStatusResponseDto(checkedAt = "2026-12-13T01:00:00Z", ready = true))

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                cliJsonError(503, """{"error":{"code":"temporary_overloaded","message":"retry shortly"}}""")

            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> =
                jsonError(
                    501,
                    """{"error":{"code":"capability_unavailable","capability":"app.self_update","reason":"disabled","message":"disabled"}}""",
                )

            override suspend fun restartServerUpdate(body: EmptyJsonBodyDto): Response<ServerUpdateStatusDto> =
                jsonError(503, """{"error":{"code":"upstream_unavailable","message":"temporary 503"}}""")
        }

        val repo = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api)
        val overview = repo.loadOverview(refresh = false).getOrThrow()
        assertEquals(CapabilityAvailability.UNKNOWN, overview.appSelfUpdateCapability.availability)
        assertEquals(CapabilityAvailability.UNKNOWN, overview.providersCliUpdateCapability.availability)
        assertEquals(UpdateRemoteBlockReason.CAPABILITY_UNKNOWN, overview.serverUpdate?.remoteInstallBlockedReason)
        assertFalse(overview.serverUpdate?.updateAvailable == true)
        assertFalse(overview.serverUpdate?.effectiveUpdateAvailable == true)
        assertTrue(overview.providerCliTools.all { it.remoteUpdateAccess == RemoteUpdateAccess.MOBILE_POLICY_BLOCKED })
        assertTrue(overview.providerCliTools.all { it.checkStatus == CliUpdateCheckStatus.CHECK_ON_HOST })

        val capErr = repo.installServerUpdate().exceptionOrNull() as? UpdateActionException
        assertNotNull(capErr)
        assertEquals(UpdateActionFailureKind.CAPABILITY_UNAVAILABLE, capErr?.kind)
        assertEquals("app.self_update", capErr?.capability)
        assertEquals("disabled", capErr?.reason)

        val generic503 = repo.restartServerUpdate().exceptionOrNull() as? UpdateActionException
        assertNotNull(generic503)
        assertEquals(UpdateActionFailureKind.SERVER_ERROR, generic503?.kind)
        assertEquals(503, generic503?.httpStatus)
    }

    @Test
    fun totalOfflineFailureReturnsFailureWhilePartialFailureSurfacesExplicitError() = runTest {
        val offlineApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> = throw IOException("offline")
            override suspend fun getBotsStatus() = throw IOException("offline")
            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> = throw IOException("offline")
            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> = throw IOException("offline")
            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> = throw IOException("offline")
        }
        val offlineResult = UpdatesRepositoryImpl(hostRepo("mobile:standard"), offlineApi).loadOverview(refresh = true)
        assertTrue(offlineResult.isFailure)
        val err = offlineResult.exceptionOrNull() as? UpdateActionException
        assertEquals(UpdateActionFailureKind.OFFLINE, err?.kind)

        val partialApi = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                throw IOException("updates endpoint down")

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(SetupStatusResponseDto(checkedAt = "2026-12-13T01:00:00Z", ready = true))

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                cliJsonError(403, """{"error":{"code":"forbidden"}}""")
        }
        val partialOverview = UpdatesRepositoryImpl(hostRepo("mobile:standard"), partialApi).loadOverview(refresh = true).getOrThrow()
        assertNull(partialOverview.serverUpdate)
        assertNotNull(partialOverview.serverUpdateError)
        assertTrue(partialOverview.hasPartialOrLoadError)
    }

    @Test
    fun readOnlyScopeBlocksAllRemoteMutationsWithZeroHttpSideEffects() = runTest {
        var mutationCalls = 0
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
                return Response.success(ProviderCliUpdateStatusDto(provider = providerId))
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo("mobile:readonly"), api)
        val r1 = repo.installServerUpdate()
        val r2 = repo.restartServerUpdate()
        val r3 = repo.rollbackServerUpdate()
        val r4 = repo.triggerProviderCliUpdate(ProviderId("claude"))

        assertEquals(0, mutationCalls)
        listOf(r1, r2, r3, r4).forEach { result ->
            assertTrue(result.isFailure)
            val ex = result.exceptionOrNull() as? UpdateActionException
            assertEquals(UpdateActionFailureKind.READ_ONLY_SCOPE, ex?.kind)
        }
    }

    @Test
    fun mapsDeferAndGuardErrorsAndPreservesVerifiedMatchingBeforeVersion() = runTest {
        var triggerCall = 0
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(appSelfUpdate = "available", cliUpdate = "available"))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.14",
                        latest = "0.7.15",
                        state = "failed",
                        installError = "signature verification failed",
                        installed = listOf(ServerInstalledVersionDto("0.7.14", current = true, valid = true)),
                    ),
                )

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checkedAt = "2026-12-13T01:05:00Z",
                        ready = true,
                        checks = listOf(
                            SetupCheckDto(id = "claude", label = "Claude CLI", state = "ok", installed = true, version = "1.0.21"),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                Response.success(
                    ProviderCliUpdateStatusDto(
                        provider = providerId,
                        installed = true,
                        currentVersion = "1.0.21",
                        latestVersion = "1.0.22",
                        newVersionAvailable = true,
                        state = "idle",
                        lastUpdate = ProviderCliUpdateRecordDto(
                            startedAt = "2026-12-13T01:00:00Z",
                            finishedAt = "2026-12-13T01:00:12Z",
                            outcome = "failed",
                            beforeVersion = "1.0.21",
                            afterVersion = "1.0.21",
                            exitCode = 1,
                            detail = "npm exit 1",
                        ),
                        afReinstallNeeded = true,
                        afReinstallRoots = listOf("/repo/alpha"),
                    ),
                )

            override suspend fun triggerProviderCliUpdate(providerId: String, body: EmptyJsonBodyDto): Response<ProviderCliUpdateStatusDto> {
                triggerCall += 1
                return when (triggerCall) {
                    1 -> cliJsonError(409, """{"error":{"code":"provider_update_deferred","deferReason":"af_run_active","message":"active run"}}""")
                    2 -> cliJsonError(409, """{"error":{"code":"provider_update_in_progress","message":"in progress"}}""")
                    3 -> cliJsonError(403, """{"error":{"code":"estop_active","message":"estop"}}""")
                    else -> cliJsonError(409, """{"error":{"code":"host_boot_hold","message":"boot hold"}}""")
                }
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo("desktop:attach"), api)
        val overview = repo.loadOverview(refresh = false).getOrThrow()
        assertEquals("0.7.14", overview.serverUpdate?.preservedVersionAfterFailure)

        val triggerBlocked = repo.triggerProviderCliUpdate(ProviderId("claude")).exceptionOrNull() as? UpdateActionException
        assertEquals(UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE, triggerBlocked?.kind)
        assertEquals(403, triggerBlocked?.httpStatus)
        assertEquals(0, triggerCall)

        val mappedClaude = UpdatesMapper.mapProviderCliTool(
            provider = ProviderId("claude"),
            providerName = "Claude",
            scope = "desktop:owner",
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = SetupCheckDto(id = "claude", label = "Claude CLI", state = "ok", installed = true, version = "1.0.21"),
            updateDto = ProviderCliUpdateStatusDto(
                provider = "claude",
                installed = true,
                currentVersion = "1.0.21",
                latestVersion = "1.0.22",
                newVersionAvailable = true,
                state = "idle",
                lastUpdate = ProviderCliUpdateRecordDto(
                    startedAt = "2026-12-13T01:00:00Z",
                    finishedAt = "2026-12-13T01:00:12Z",
                    outcome = "failed",
                    beforeVersion = "1.0.21",
                    afterVersion = "1.0.21",
                    exitCode = 1,
                    detail = "npm exit 1",
                ),
                afReinstallNeeded = true,
                afReinstallRoots = listOf("/repo/alpha"),
            ),
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
        )
        assertEquals(CliUpdateOutcome.FAILED, mappedClaude.lastUpdate?.outcome)
        assertEquals("1.0.21", mappedClaude.preservedVersionAfterFailure)
        assertTrue(mappedClaude.afReinstallNeeded)
        assertEquals(listOf("/repo/alpha"), mappedClaude.afReinstallRoots)

        assertEquals(
            UpdateActionFailureKind.UPDATE_DEFERRED,
            UpdatesMapper.translateHttpError(
                409,
                com.agentflow.mobile.core.network.dto.ApiErrorDetailDto(
                    code = "provider_update_deferred",
                    deferReason = "af_run_active",
                    message = "active run",
                ),
                "fallback",
            ).kind,
        )
        assertEquals(
            UpdateActionFailureKind.UPDATE_IN_PROGRESS,
            UpdatesMapper.translateHttpError(
                409,
                com.agentflow.mobile.core.network.dto.ApiErrorDetailDto(
                    code = "provider_update_in_progress",
                    message = "in progress",
                ),
                "fallback",
            ).kind,
        )
        assertEquals(
            UpdateActionFailureKind.ESTOP_ACTIVE,
            UpdatesMapper.translateHttpError(
                403,
                com.agentflow.mobile.core.network.dto.ApiErrorDetailDto(
                    code = "estop_active",
                    message = "estop",
                ),
                "fallback",
            ).kind,
        )
        assertEquals(
            UpdateActionFailureKind.HOST_BOOT_HOLD,
            UpdatesMapper.translateHttpError(
                409,
                com.agentflow.mobile.core.network.dto.ApiErrorDetailDto(
                    code = "host_boot_hold",
                    message = "boot hold",
                ),
                "fallback",
            ).kind,
        )
    }

    @Test
    fun revoked401AndOfflineProduceZeroMutationSideEffects() = runTest {
        var mutationCalls = 0
        val api401 = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                return Response.error(401, """{"error":{"code":"unauthorized"}}""".toResponseBody("application/json".toMediaType()))
            }

            override suspend fun installServerUpdate(request: ServerUpdateInstallRequestDto): Response<ServerUpdateStatusDto> {
                mutationCalls += 1
                return jsonError(401, """{"error":{"code":"unauthorized"}}""")
            }
        }
        val res401 = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api401).loadOverview()
        assertTrue(res401.exceptionOrNull() is UnauthorizedSessionException)
        assertEquals(0, mutationCalls)
    }

    @Test
    fun installedLoggedOutCliMapsToWarningWhilePreservingAllFiveStates() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities(appSelfUpdate = "unavailable", cliUpdate = "available"))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14", enabled = false))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(
                    SetupStatusResponseDto(
                        checkedAt = "2026-12-14T18:00:00Z",
                        ready = false,
                        checks = listOf(
                            SetupCheckDto(
                                id = "claude",
                                label = "Claude Code",
                                state = "missing",
                                installed = true,
                                version = "2.1.101",
                                executablePath = "/usr/local/bin/claude",
                                loggedIn = false,
                                message = "Claude Code 로그인이 필요합니다",
                            ),
                            SetupCheckDto(
                                id = "codex",
                                label = "Codex",
                                state = "missing",
                                installed = false,
                                message = "Codex가 설치되지 않았습니다",
                            ),
                            SetupCheckDto(
                                id = "agy",
                                label = "Antigravity CLI",
                                state = "error",
                                installed = false,
                                message = "실행 파일이 깨졌습니다",
                                broken = listOf(
                                    BrokenExecutableDto(
                                        path = "/usr/local/bin/agy",
                                        code = "broken_symlink",
                                        reason = "missing target",
                                    ),
                                ),
                            ),
                            SetupCheckDto(
                                id = "github",
                                label = "GitHub CLI",
                                state = "missing",
                                installed = true,
                                version = "2.67.0",
                                executablePath = "/opt/homebrew/bin/gh",
                                loggedIn = false,
                                message = "GitHub CLI 로그인이 필요합니다",
                            ),
                        ),
                    ),
                )

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                when (providerId) {
                    "claude" -> cliJsonError(403, """{"error":{"code":"forbidden","message":"mobile forbidden"}}""")
                    "codex" -> cliJsonError(409, """{"error":{"code":"conflict","message":"probe busy"}}""")
                    else -> cliJsonError(403, """{"error":{"code":"forbidden","message":"mobile forbidden"}}""")
                }
        }

        val overview = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api).loadOverview(refresh = false).getOrThrow()

        val claude = overview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(CliInstallState.WARNING, claude.installState)
        assertTrue(claude.installed)
        assertTrue(claude.isCurrentlyRunnable)
        assertFalse(claude.isConfirmedUnrunnable)
        assertEquals("로그인 필요", claude.statusPillLabelKo)
        assertEquals("2.1.101", claude.currentVersion)
        assertNull(claude.executablePath)
        assertEquals(false, claude.loggedIn)
        assertEquals("Claude Code 로그인이 필요합니다", claude.setupMessage)
        assertNull(claude.lastHealthyCache)
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, claude.remoteUpdateAccess)

        val codex = overview.providerCliTools.first { it.provider == ProviderId("codex") }
        assertEquals(CliInstallState.MISSING, codex.installState)
        assertFalse(codex.installed)
        assertTrue(codex.isConfirmedUnrunnable)
        assertNull(codex.currentVersion)
        assertNull(codex.executablePath)
        assertNull(codex.probeHttpStatus)
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, codex.remoteUpdateAccess)

        val agy = overview.providerCliTools.first { it.provider == ProviderId("agy") }
        assertEquals(CliInstallState.BROKEN, agy.installState)
        assertFalse(agy.installed)
        assertTrue(agy.isConfirmedUnrunnable)
        assertEquals(1, agy.brokenExecutables.size)

        val gh = overview.systemCliTools.first { it.id == "github" }
        assertEquals(CliInstallState.WARNING, gh.installState)
        assertTrue(gh.installed)
        assertEquals("로그인 필요", gh.statusPillLabelKo)
        assertEquals("2.67.0", gh.version)
        assertEquals("/opt/homebrew/bin/gh", gh.executablePath)
        assertEquals(false, gh.loggedIn)
        assertEquals("GitHub CLI 로그인이 필요합니다", gh.message)

        val conflictTool = UpdatesMapper.mapProviderCliTool(
            provider = ProviderId("claude"),
            providerName = "Claude",
            scope = "desktop:owner",
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = SetupCheckDto(
                id = "claude",
                label = "Claude Code",
                state = "missing",
                installed = true,
                version = "2.1.101",
                executablePath = "/usr/local/bin/claude",
                loggedIn = false,
                message = "Claude Code 로그인이 필요합니다",
            ),
            updateDto = ProviderCliUpdateStatusDto(provider = "claude", installed = false),
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
        )
        assertEquals(CliInstallState.MISSING, conflictTool.installState)
        assertFalse(conflictTool.installed)
        assertEquals("2.1.101", conflictTool.unconfirmedObservedVersion)
    }

    @Test
    fun mapsExtendedReadOnlyCliUpdateStatusWithRedactedMobileNulls() {
        val mapped = UpdatesMapper.mapProviderCliTool(
            provider = ProviderId("codex"),
            providerName = "Codex",
            scope = "mobile:standard",
            cliUpdateCapability = CapabilityDecision(CapabilityAvailability.AVAILABLE),
            setupCheck = null,
            updateDto = ProviderCliUpdateStatusDto(
                provider = "codex",
                installed = true,
                currentVersion = "0.179.0",
                latestVersion = "0.180.0",
                newVersionAvailable = true,
                checkStatus = "update_available",
                latestPublishedAt = "2026-12-19T00:00:00Z",
                checkedAt = "2026-12-20T01:00:00Z",
                installMethod = "native",
                executablePath = null,
                state = "idle",
                lastUpdate = ProviderCliUpdateRecordDto(
                    startedAt = "2026-12-19T00:00:00Z",
                    finishedAt = "2026-12-19T00:00:10Z",
                    outcome = "updated",
                    beforeVersion = "0.178.0",
                    afterVersion = "0.179.0",
                    exitCode = 0,
                    detail = null,
                    trigger = "auto",
                    targetVersion = "0.179.0",
                    outcomeDetail = "upgraded",
                    failureClass = null,
                ),
                afReinstallNeeded = true,
                afReinstallRoots = emptyList(),
                autoUpdate = ProviderCliAutoUpdateDto(
                    enabled = true,
                    effectiveEnabled = true,
                    eligible = false,
                    deferReason = "release_soak_pending",
                    nextEligibleAt = "2026-12-20T00:00:00Z",
                    retryCount = 0,
                    maxRetries = 1,
                    autoPausedReason = null,
                ),
                postUpdateCheck = ProviderCliPostUpdateCheckDto(
                    status = "degraded",
                    issues = listOf("mcp: server disconnected"),
                ),
            ),
            probeAccess = RemoteUpdateAccess.AVAILABLE,
            probeMessage = null,
        )

        assertEquals(CliUpdateCheckStatus.UPDATE_AVAILABLE, mapped.checkStatus)
        assertEquals("native", mapped.installMethod)
        assertEquals("2026-12-20T01:00:00Z", mapped.checkedAt)
        assertNull(mapped.executablePath)
        assertEquals("", mapped.lastUpdate?.detail)
        assertEquals("upgraded", mapped.lastUpdate?.outcomeDetail)
        assertEquals("켜짐", mapped.autoUpdate?.badgeLabelKo)
        assertEquals("release_soak_pending", mapped.autoUpdate?.deferReason)
        assertEquals(CliPostUpdateCheckStatus.DEGRADED, mapped.postUpdateCheck?.status)
        assertEquals(listOf("mcp: server disconnected"), mapped.postUpdateCheck?.issues)
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, mapped.remoteUpdateAccess)
    }

    @Test
    fun usesCachedCliUpdateSummaryFromServerUpdatesWithoutCallingBlockedProviderUpdateEndpoints() = runTest {
        var providerUpdateCalls = 0
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities())

            override suspend fun getBotsStatus() = Response.success(
                com.agentflow.mobile.core.network.dto.BotsStatusDto(estop = false),
            )

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.15",
                        latest = "0.7.15",
                        updateAvailable = false,
                        cliUpdateSummary = listOf(
                            MobileCliUpdateSummaryItemDto(
                                provider = "claude",
                                currentVersion = "2.1.353",
                                latestVersion = "2.1.353",
                                displayState = "up_to_date",
                                checkedAt = "2026-12-20T01:00:00Z",
                            ),
                            MobileCliUpdateSummaryItemDto(
                                provider = "codex",
                                currentVersion = "0.179.0",
                                latestVersion = "0.180.0",
                                displayState = "update_available",
                                checkedAt = "2026-12-20T01:00:00Z",
                            ),
                            MobileCliUpdateSummaryItemDto(
                                provider = "agy",
                                currentVersion = "1.6.1",
                                latestVersion = null,
                                displayState = "unavailable",
                                checkedAt = "2026-12-20T01:00:00Z",
                            ),
                        ),
                    ),
                )

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(SetupStatusResponseDto(checkedAt = "2026-12-20T01:00:00Z", ready = true))

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> {
                providerUpdateCalls += 1
                return cliJsonError(403, """{"error":{"code":"forbidden","message":"forbidden"}}""")
            }
        }

        val repo = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api)
        val overview = repo.loadOverview(refresh = false).getOrThrow()

        assertEquals(0, providerUpdateCalls)
        val codex = overview.providerCliTools.first { it.provider == ProviderId("codex") }
        assertEquals("0.179.0", codex.currentVersion)
        assertEquals("0.180.0", codex.latestVersion)
        assertEquals(CliUpdateCheckStatus.UPDATE_AVAILABLE, codex.checkStatus)
        assertEquals(RemoteUpdateAccess.MOBILE_POLICY_BLOCKED, codex.remoteUpdateAccess)
        assertNull(codex.executablePath)

        val triggerRes = repo.triggerProviderCliUpdate(ProviderId("codex"))
        assertTrue(triggerRes.isFailure)
        val triggerErr = triggerRes.exceptionOrNull() as? UpdateActionException
        assertEquals(UpdateActionFailureKind.FORBIDDEN_MOBILE_SCOPE, triggerErr?.kind)
        assertEquals(0, providerUpdateCalls)
    }

    @Test
    fun unknownDisplayStateAndNullVersionNeverRenderAsUpToDateOnMobileSummary() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotWithCapabilities())

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(
                    ServerUpdateStatusDto(
                        current = "0.7.15",
                        latest = "0.7.15",
                        updateAvailable = false,
                        cliUpdateSummary = listOf(
                            MobileCliUpdateSummaryItemDto(
                                provider = "claude",
                                currentVersion = "2.1.353",
                                latestVersion = null,
                                displayState = "up_to_date",
                                checkedAt = "2026-12-20T01:00:00Z",
                            ),
                            MobileCliUpdateSummaryItemDto(
                                provider = "codex",
                                currentVersion = "0.179.0",
                                latestVersion = "0.180.0",
                                displayState = "future_unknown_state",
                                checkedAt = "2026-12-20T01:00:00Z",
                            ),
                        ),
                    ),
                )

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> =
                Response.success(SetupStatusResponseDto(checkedAt = "2026-12-20T01:00:00Z", ready = true))

            override suspend fun getProviderCliUpdate(providerId: String): Response<ProviderCliUpdateStatusDto> =
                error("mobile scope must not call /api/providers/$providerId/update")
        }

        val overview = UpdatesRepositoryImpl(hostRepo("mobile:standard"), api).loadOverview(refresh = false).getOrThrow()
        val claude = overview.providerCliTools.first { it.provider == ProviderId("claude") }
        assertEquals(CliUpdateCheckStatus.UNAVAILABLE, claude.checkStatus)
        val codex = overview.providerCliTools.first { it.provider == ProviderId("codex") }
        assertEquals(CliUpdateCheckStatus.CHECK_ON_HOST, codex.checkStatus)
        assertEquals("컴퓨터에서 확인", codex.checkStatus.labelKo)
        val agy = overview.providerCliTools.first { it.provider == ProviderId("agy") }
        assertEquals(CliUpdateCheckStatus.CHECK_ON_HOST, agy.checkStatus)
    }
}
