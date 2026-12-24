package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.ProviderAccountDetailDto
import com.agentflow.mobile.core.network.dto.ProviderAccountEnvelopeDto
import com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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
}
