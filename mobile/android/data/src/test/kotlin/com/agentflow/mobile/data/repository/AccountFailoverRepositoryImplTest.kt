package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.ProviderAccountDetailDto
import com.agentflow.mobile.core.network.dto.ProviderAccountEnvelopeDto
import com.agentflow.mobile.core.network.dto.ProviderAccountFailoverPolicyDto
import com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto
import com.agentflow.mobile.core.network.dto.ProvidersSettingsDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.HostBinding
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class AccountFailoverRepositoryImplTest {

    @Test
    fun loadsSnapshotAndAccountsAndPatchesSettingsThroughServerApi() = runTest {
        val patches = mutableListOf<JsonObject>()
        var rejectPatch: String? = null
        val policies = linkedMapOf(
            "claude" to ProviderAccountFailoverPolicyDto(false, listOf("acc-c1")),
            "codex" to ProviderAccountFailoverPolicyDto(false, listOf("acc-x1", "acc-x2")),
        )
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(SnapshotResponseDto(settings = DeskSettingsDto(ProvidersSettingsDto(policies.toMap()))))

            override suspend fun getProviderAccounts(): Response<ProviderAccountsResponseDto> =
                Response.success(
                    ProviderAccountsResponseDto(
                        accounts = listOf(
                            ProviderAccountEnvelopeDto("acc-c1", ProviderAccountDetailDto("acc-c1", "claude", "Claude 개인", "subscription_cli", true, 0)),
                            ProviderAccountEnvelopeDto("acc-x1", ProviderAccountDetailDto("acc-x1", "codex", "Codex 주계정", "subscription_cli", true, 0)),
                            ProviderAccountEnvelopeDto("acc-x2", ProviderAccountDetailDto("acc-x2", "codex", "Codex 백업", "subscription_cli", true, 1)),
                        ),
                    ),
                )

            override suspend fun getUsageLimits(binding: HostBinding?): Response<RateLimitsDto> =
                Response.success(
                    RateLimitsDto(
                        windows = listOf(
                            RateLimitWindowDto(provider = "codex", accountId = "acc-x1", windowId = "5h", status = "limited", usedPercent = 100.0),
                            RateLimitWindowDto(provider = "codex", accountId = "acc-x2", windowId = "5h", status = "ok", usedPercent = 28.0),
                            RateLimitWindowDto(provider = "claude", accountId = "acc-c1", windowId = "5h", status = "expired", usedPercent = 100.0, stale = false),
                            RateLimitWindowDto(provider = "claude", accountId = "acc-c1", windowId = "7d", status = "limited", usedPercent = 100.0, stale = true),
                        ),
                    ),
                )

            override suspend fun patchSettings(body: JsonObject): Response<DeskSettingsDto> {
                patches += body
                rejectPatch?.let { msg ->
                    rejectPatch = null
                    return Response.error(
                        400,
                        """{"error":{"code":"invalid_settings_patch","message":"$msg"}}"""
                            .toResponseBody("application/json".toMediaType()),
                    )
                }
                val failoverMap = body["providers"]?.jsonObject?.get("accountFailover")?.jsonObject.orEmpty()
                failoverMap.forEach { (prov, elem) ->
                    val obj = elem.jsonObject
                    val prev = policies[prov] ?: ProviderAccountFailoverPolicyDto()
                    policies[prov] = ProviderAccountFailoverPolicyDto(
                        autoSwitchOnLimit = obj["autoSwitchOnLimit"]?.jsonPrimitive?.booleanOrNull ?: prev.autoSwitchOnLimit,
                        backupAccountIds = obj["backupAccountIds"]?.jsonArray?.map { it.jsonPrimitive.content } ?: prev.backupAccountIds,
                    )
                }
                return Response.success(DeskSettingsDto(ProvidersSettingsDto(policies.toMap())))
            }
        }

        val repo = AccountFailoverRepositoryImpl(FakeHostRepository(), api)
        val loaded = repo.load().getOrThrow()
        assertFalse(loaded.policies[AccountFailoverProvider.CODEX]?.autoSwitchOnLimit ?: true)
        assertEquals(listOf("acc-x1", "acc-x2"), loaded.policies[AccountFailoverProvider.CODEX]?.backupAccountIds)
        val x1 = loaded.accounts.first { it.id == "acc-x1" }
        val x2 = loaded.accounts.first { it.id == "acc-x2" }
        val c1 = loaded.accounts.first { it.id == "acc-c1" }
        assertTrue(x1.isLimited)
        assertEquals(72, x2.remainingPercent)
        assertFalse(c1.isLimited)
        assertEquals(null, c1.remainingPercent)

        val toggled = repo.patchPolicy(AccountFailoverProvider.CODEX, autoSwitchOnLimit = true, backupAccountIds = null).getOrThrow()
        assertTrue(toggled[AccountFailoverProvider.CODEX]?.autoSwitchOnLimit == true)
        assertEquals(1, patches.size)

        val reordered = repo.patchPolicy(AccountFailoverProvider.CODEX, autoSwitchOnLimit = null, backupAccountIds = listOf("acc-x2", "acc-x1")).getOrThrow()
        assertEquals(listOf("acc-x2", "acc-x1"), reordered[AccountFailoverProvider.CODEX]?.backupAccountIds)

        rejectPatch = "Unknown backup account"
        val failed = repo.patchPolicy(AccountFailoverProvider.AGY, autoSwitchOnLimit = null, backupAccountIds = listOf("bad-id"))
        assertTrue(failed.isFailure)
        assertEquals("Unknown backup account", failed.exceptionOrNull()?.message)
    }
}
