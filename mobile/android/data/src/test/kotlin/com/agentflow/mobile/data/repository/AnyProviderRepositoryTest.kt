package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.CliInstallState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.ProviderAccountDetailDto
import com.agentflow.mobile.core.network.dto.ProviderAccountEnvelopeDto
import com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.ServerUpdateStatusDto
import com.agentflow.mobile.core.network.dto.SetupCheckDto
import com.agentflow.mobile.core.network.dto.SetupStatusResponseDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import java.io.IOException
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class AnyProviderRepositoryTest {
    private fun hosts() = FakeHostRepository().apply {
        activeProfile.value = HostProfile(
            id = "h1",
            displayName = "desk",
            baseUrl = "https://desk.example.test",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = "mobile:standard",
            isActive = true,
        )
    }

    private fun account(id: String, kind: String) = ProviderAccountEnvelopeDto(
        id = id,
        account = ProviderAccountDetailDto(id = id, providerKind = kind, label = id, authMode = "subscription_cli", enabled = true),
    )

    @Test
    fun everyAccountIsKeptWithTheServerNameAndItsOwnLimit() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(SnapshotResponseDto(settings = DeskSettingsDto(), providers = newProviderDescriptors))

            override suspend fun getProviderAccounts(): Response<ProviderAccountsResponseDto> = Response.success(
                ProviderAccountsResponseDto(
                    listOf(
                        account("c1", "claude-code"),
                        account("a1", "aurora-cli"),
                        account("o1", "ollama"),
                        account("blank", " "),
                    ),
                ),
            )

            override suspend fun getUsageLimits(binding: HostBinding?): Response<RateLimitsDto> = Response.success(
                RateLimitsDto(
                    listOf(
                        RateLimitWindowDto(provider = "aurora", accountId = "a1", windowId = "5h", usedPercent = 40.0),
                        RateLimitWindowDto(provider = "claude", accountId = "a1", windowId = "7d", usedPercent = 90.0),
                    ),
                ),
            )
        }

        val loaded = AccountFailoverRepositoryImpl(hosts(), api).load().getOrThrow()

        assertEquals(
            listOf("claude" to "Claude", "aurora" to "오로라", "ollama" to "ollama"),
            loaded.accounts.map { it.provider.wire to it.providerName },
        )
        assertNull(loaded.accounts[0].remainingPercent)
        assertEquals(60, loaded.accounts[1].remainingPercent)
        assertEquals(1, loaded.accounts[1].quotaWindows.size)

        val slices = AccountFailoverProjection.buildSlices(loaded)
        assertEquals(
            listOf("Claude", "Codex", "Antigravity", "오로라", "노바 로컬", "ollama"),
            slices.map { it.providerName },
        )
        assertEquals(listOf("노바 로컬"), slices.filterNot { it.usesLogin }.map { it.providerName })
        assertEquals("정해지지 않음", loaded.providers.nameOf(null))
    }

    @Test
    fun cliRowsFollowTheServerProviderList() = runTest {
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(SnapshotResponseDto(providers = newProviderDescriptors))

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> = Response.success(
                SetupStatusResponseDto(
                    checks = listOf(
                        SetupCheckDto(id = "claude", label = "Claude Code", state = "ok", installed = true, version = "1.0.0"),
                        SetupCheckDto(id = "aurora-cli", label = "오로라 CLI", state = "ok", installed = true, version = "3.2.1"),
                        SetupCheckDto(id = "git", label = "Git", state = "ok", installed = true, version = "2.50.0"),
                    ),
                ),
            )
        }

        val overview = UpdatesRepositoryImpl(hosts(), api).loadOverview(refresh = false).getOrThrow()
        val tools = overview.providerCliTools.associateBy { it.provider }

        assertEquals(listOf("claude", "codex", "agy", "aurora", "nova-local"), overview.providerCliTools.map { it.provider.wire })
        assertEquals("오로라 CLI", tools.getValue(ProviderId("aurora")).label)
        assertEquals("3.2.1", tools.getValue(ProviderId("aurora")).currentVersion)
        assertEquals("노바 로컬 CLI", tools.getValue(ProviderId("nova-local")).label)
        assertEquals(CliInstallState.UNKNOWN, tools.getValue(ProviderId("nova-local")).installState)
        assertTrue(tools.getValue(ProviderId("nova-local")).setupMessage.contains("설치 정보를 보내지 않았습니다"))
        assertEquals("", tools.getValue(ProviderId("claude")).setupMessage)
        assertEquals(listOf("git"), overview.systemCliTools.map { it.id })
    }

    @Test
    fun cliRowsKeepTheirStateWhenOnlyTheProviderListFails() = runTest {
        var listed = true
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                if (listed) Response.success(SnapshotResponseDto(providers = newProviderDescriptors)) else throw IOException("offline")

            override suspend fun getServerUpdates(refresh: Int?): Response<ServerUpdateStatusDto> =
                Response.success(ServerUpdateStatusDto(current = "0.7.14"))

            override suspend fun getSetupStatus(refresh: Int?): Response<SetupStatusResponseDto> = Response.success(
                SetupStatusResponseDto(
                    checks = listOf(
                        SetupCheckDto(id = "aurora-cli", label = "오로라 CLI", state = "ok", installed = true, version = "3.2.1"),
                        SetupCheckDto(id = "git", label = "Git", state = "ok", installed = true, version = "2.50.0"),
                    ),
                ),
            )
        }
        val repository = UpdatesRepositoryImpl(hosts(), api)
        val before = repository.loadOverview(refresh = false).getOrThrow()
        listed = false
        val after = repository.loadOverview(refresh = true).getOrThrow()

        assertEquals(before.providerCliTools.map { it.provider }, after.providerCliTools.map { it.provider })
        val aurora = after.providerCliTools.single { it.provider == ProviderId("aurora") }
        assertEquals(CliInstallState.READY, aurora.installState)
        assertEquals("3.2.1", aurora.currentVersion)
        assertEquals(listOf("git"), after.systemCliTools.map { it.id })
        assertTrue(after.capabilitiesError != null)
    }
}
