package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.domain.repository.*
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.*
import kotlinx.serialization.json.*

@Singleton
class AccountFailoverRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : AccountFailoverRepository {

    override suspend fun load(): Result<AccountFailoverSnapshot> = runCatching {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val snapRes = api.getSnapshot()
        if (snapRes.code() == 401) throw UnauthorizedSessionException()
        val settingsDto = snapRes.body()?.settings ?: run {
            val res = api.getSettings()
            if (res.code() == 401) throw UnauthorizedSessionException()
            if (!res.isSuccessful) throw IllegalStateException(parseApiError(res.errorBody()?.string())?.message ?: "설정을 불러오지 못했습니다 (HTTP ${res.code()})")
            res.body() ?: DeskSettingsDto()
        }
        val accountsRes = api.getProviderAccounts()
        if (accountsRes.code() == 401) throw UnauthorizedSessionException()
        if (!accountsRes.isSuccessful) throw IllegalStateException(parseApiError(accountsRes.errorBody()?.string())?.message ?: "프로바이더 계정을 불러오지 못했습니다 (HTTP ${accountsRes.code()})")
        val limits = runCatching { api.getUsageLimits() }.getOrNull()?.body()?.windows.orEmpty()
        val accounts = accountsRes.body()?.accounts.orEmpty().mapNotNull { envelope ->
            val d = envelope.account
            if (d.archivedAt != null) return@mapNotNull null
            val provider = AccountFailoverProvider.fromWire(d.providerKind) ?: return@mapNotNull null
            val id = d.id.ifBlank { envelope.id }
            if (id.isBlank()) return@mapNotNull null
            val q = summarizeQuota(limits, provider, id)
            ProviderAccountItem(id, provider, d.label.ifBlank { id }, d.authMode, d.enabled, d.priority, q.remainingPercent, q.isLimited, q.resetsAt)
        }.toImmutableList()
        AccountFailoverSnapshot(policies = mapPolicies(settingsDto), accounts = accounts)
    }

    override suspend fun patchPolicy(provider: AccountFailoverProvider, autoSwitchOnLimit: Boolean?, backupAccountIds: List<String>?): Result<ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData>> = runCatching {
        if (hostRepository.activeProfile.value == null) throw HostNotConnectedException()
        val patch = buildJsonObject { putJsonObject("providers") { putJsonObject("accountFailover") { putJsonObject(provider.wire) {
            autoSwitchOnLimit?.let { put("autoSwitchOnLimit", it) }
            backupAccountIds?.let { ids -> putJsonArray("backupAccountIds") { ids.forEach(::add) } }
        } } } }
        val res = api.patchSettings(patch)
        if (res.code() == 401) throw UnauthorizedSessionException()
        val body = res.body()
        if (!res.isSuccessful || body == null) throw IllegalStateException(parseApiError(res.errorBody()?.string())?.message ?: "설정을 저장하지 못했습니다 (HTTP ${res.code()})")
        mapPolicies(body)
    }

    private fun mapPolicies(dto: DeskSettingsDto): ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData> {
        val rawMap = dto.providers.accountFailover
        if (rawMap.isEmpty()) return persistentMapOf()
        return AccountFailoverProvider.entries.associateWith { provider ->
            val raw = rawMap[provider.wire]
            ProviderFailoverPolicyData(raw?.autoSwitchOnLimit ?: false, raw?.backupAccountIds.orEmpty().toImmutableList())
        }.toImmutableMap()
    }

    private data class AccountQuotaSummary(val remainingPercent: Int?, val isLimited: Boolean, val resetsAt: String?)

    private fun summarizeQuota(windows: List<RateLimitWindowDto>, provider: AccountFailoverProvider, accountId: String): AccountQuotaSummary {
        val matching = windows.filter {
            AccountFailoverProvider.fromWire(it.provider) == provider &&
                !it.stale &&
                !it.status.equals("expired", ignoreCase = true) &&
                !it.status.equals("stale", ignoreCase = true) &&
                it.accountId?.trim() == accountId
        }
        if (matching.isEmpty()) return AccountQuotaSummary(null, false, null)
        return AccountQuotaSummary(
            remainingPercent = matching.mapNotNull { AccountFailoverProjection.remainingPercentFromUsed(it.usedPercent) }.minOrNull(),
            isLimited = matching.any { it.status.equals("limited", ignoreCase = true) },
            resetsAt = matching.mapNotNull { it.resetsAt?.trim()?.takeIf(String::isNotEmpty) }.minOrNull(),
        )
    }
}
