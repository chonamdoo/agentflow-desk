package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.domain.repository.*
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.*
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.*

@Singleton
class AccountFailoverRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : AccountFailoverRepository {

    private fun checkUnauthorizedForCurrentHost(startedHostId: String, startedPairedAt: Long) {
        val current = hostRepository.activeProfile.value
        if (current == null || current.id != startedHostId || current.pairedAtEpochMs != startedPairedAt) {
            throw CancellationException("Host changed before 401 response arrived")
        }
        throw UnauthorizedSessionException()
    }

    override suspend fun load(): Result<AccountFailoverSnapshot> = runCatching {
        val activeHost = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        val snapRes = api.getSnapshot()
        if (snapRes.code() == 401) checkUnauthorizedForCurrentHost(activeHost.id, activeHost.pairedAtEpochMs)
        val settingsDto = snapRes.body()?.settings ?: run {
            val res = api.getSettings()
            if (res.code() == 401) checkUnauthorizedForCurrentHost(activeHost.id, activeHost.pairedAtEpochMs)
            if (!res.isSuccessful) throw IllegalStateException(parseApiError(res.errorBody()?.string())?.message ?: "설정을 불러오지 못했습니다 (HTTP ${res.code()})")
            res.body() ?: DeskSettingsDto()
        }
        val accountsRes = api.getProviderAccounts()
        if (accountsRes.code() == 401) checkUnauthorizedForCurrentHost(activeHost.id, activeHost.pairedAtEpochMs)
        if (!accountsRes.isSuccessful) throw IllegalStateException(parseApiError(accountsRes.errorBody()?.string())?.message ?: "프로바이더 계정을 불러오지 못했습니다 (HTTP ${accountsRes.code()})")
        val limits = runCatching { api.getUsageLimits() }.getOrNull()?.body()?.windows.orEmpty()
        val accounts = accountsRes.body()?.accounts.orEmpty().mapNotNull { envelope ->
            val d = envelope.account
            if (d.archivedAt != null) return@mapNotNull null
            val provider = AccountFailoverProvider.fromWire(d.providerKind) ?: return@mapNotNull null
            val id = d.id.ifBlank { envelope.id }
            if (id.isBlank()) return@mapNotNull null
            val q = summarizeQuota(limits, provider, id)
            ProviderAccountItem(
                id = id,
                provider = provider,
                label = d.label.ifBlank { id },
                authMode = d.authMode,
                enabled = d.enabled,
                priority = d.priority,
                remainingPercent = q.remainingPercent,
                isLimited = q.isLimited,
                resetsAt = q.resetsAt,
                displayAlias = d.displayAlias,
                defaultDisplayNumber = d.defaultDisplayNumber,
                verificationState = envelope.status?.verificationState,
                isolationStatus = envelope.status?.isolationStatus,
                failureClass = envelope.status?.failureClass,
                lastCheckedAt = envelope.status?.lastCheckedAt,
            )
        }.toImmutableList()
        AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = accounts,
            allowConversationAccountSwitch = settingsDto.mobile.allowConversationAccountSwitch,
        )
    }

    override suspend fun patchPolicy(
        provider: AccountFailoverProvider,
        autoSwitchOnLimit: Boolean?,
        backupAccountIds: List<String>?,
    ): Result<ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData>> = Result.failure(
        IllegalStateException("구독 계정 자동 전환은 지원하지 않습니다. 계정 관리는 연결된 컴퓨터에서 수행하세요."),
    )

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
