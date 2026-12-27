package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.DeskSettingsDto
import com.agentflow.mobile.core.network.dto.ProviderAccountQuotaSnapshotDto
import com.agentflow.mobile.core.network.dto.ProviderAccountUsageMetaDto
import com.agentflow.mobile.core.network.dto.RateLimitWindowDto
import com.agentflow.mobile.data.mapper.mapProviderDirectory
import com.agentflow.mobile.domain.repository.*
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.math.roundToInt
import kotlinx.collections.immutable.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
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

    override suspend fun load(): Result<AccountFailoverSnapshot> = runSuspendCatching {
        val activeHost = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        val (snapRes, settingsDto, accountsRes, limits) = coroutineScope {
            val snapDeferred = async { api.getSnapshot() }
            val accountsDeferred = async { runSuspendCatching { api.getProviderAccounts() } }
            val limitsDeferred = async { runSuspendCatching { api.getUsageLimits() }.getOrNull()?.body()?.windows.orEmpty() }
            val snap = snapDeferred.await()
            if (snap.code() == 401) checkUnauthorizedForCurrentHost(activeHost.id, activeHost.pairedAtEpochMs)
            val resolvedSettings = snap.body()?.settings ?: run {
                val res = api.getSettings()
                if (res.code() == 401) checkUnauthorizedForCurrentHost(activeHost.id, activeHost.pairedAtEpochMs)
                if (!res.isSuccessful) throw IllegalStateException(parseApiError(res.errorBody()?.string())?.message ?: "설정을 불러오지 못했습니다 (HTTP ${res.code()})")
                res.body() ?: DeskSettingsDto()
            }
            val accounts = accountsDeferred.await().getOrThrow()
            if (accounts.code() == 401) checkUnauthorizedForCurrentHost(activeHost.id, activeHost.pairedAtEpochMs)
            if (!accounts.isSuccessful) throw IllegalStateException(parseApiError(accounts.errorBody()?.string())?.message ?: "프로바이더 계정을 불러오지 못했습니다 (HTTP ${accounts.code()})")
            FailoverReads(snap, resolvedSettings, accounts, limitsDeferred.await())
        }
        val providers = mapProviderDirectory(snapRes.body()?.providers.orEmpty())
        val accounts = accountsRes.body()?.accounts.orEmpty().mapNotNull { envelope ->
            val d = envelope.account
            if (d.archivedAt != null) return@mapNotNull null
            val provider = providers.idOf(d.providerKind) ?: return@mapNotNull null
            val id = d.id.ifBlank { envelope.id }
            if (id.isBlank()) return@mapNotNull null
            val q = buildQuota(
                statusSnapshot = envelope.status?.quotaSnapshot,
                usageMeta = envelope.status?.usage,
                windows = limits,
                providers = providers,
                provider = provider,
                accountId = id,
                authMode = d.authMode,
            )
            ProviderAccountItem(
                id = id,
                provider = provider,
                label = d.label,
                authMode = d.authMode,
                enabled = d.enabled,
                priority = d.priority,
                remainingPercent = q.remainingPercent,
                isLimited = q.isLimited,
                resetsAt = q.resetsAt,
                quotaWindows = q.windows,
                usageCheckedAt = q.usageCheckedAt,
                displayAlias = d.displayAlias,
                defaultDisplayNumber = d.defaultDisplayNumber,
                verificationState = envelope.status?.verificationState,
                isolationStatus = envelope.status?.isolationStatus,
                failureClass = envelope.status?.failureClass,
                lastCheckedAt = envelope.status?.lastCheckedAt,
                unavailableReason = envelope.status?.usage?.unavailableReason,
                providerName = providers.nameOf(provider),
            )
        }.toImmutableList()
        AccountFailoverSnapshot(
            policies = persistentMapOf(),
            accounts = accounts,
            allowConversationAccountSwitch = settingsDto.mobile.allowConversationAccountSwitch,
            providers = providers,
            allowAccountManagement = accountsRes.body()?.mobileAllowAccountManagement == true,
        )
    }

    override suspend fun patchPolicy(
        provider: ProviderId,
        autoSwitchOnLimit: Boolean?,
        backupAccountIds: List<String>?,
    ): Result<ImmutableMap<ProviderId, ProviderFailoverPolicyData>> = Result.failure(
        IllegalStateException("구독 계정 자동 전환은 지원하지 않습니다. 계정 관리는 연결된 컴퓨터에서 수행하세요."),
    )

    private data class FailoverReads(
        val snapRes: retrofit2.Response<com.agentflow.mobile.core.network.dto.SnapshotResponseDto>,
        val settingsDto: DeskSettingsDto,
        val accountsRes: retrofit2.Response<com.agentflow.mobile.core.network.dto.ProviderAccountsResponseDto>,
        val limits: List<RateLimitWindowDto>,
    )

    private data class AccountQuotaResult(
        val remainingPercent: Int?,
        val isLimited: Boolean,
        val resetsAt: String?,
        val windows: ImmutableList<AccountQuotaWindowSummary>,
        val usageCheckedAt: String?,
    )

    private fun buildQuota(
        statusSnapshot: ProviderAccountQuotaSnapshotDto?,
        usageMeta: ProviderAccountUsageMetaDto?,
        windows: List<RateLimitWindowDto>,
        providers: ProviderDirectory,
        provider: ProviderId,
        accountId: String,
        authMode: String,
    ): AccountQuotaResult {
        if (authMode == "api_key") {
            return AccountQuotaResult(null, false, null, persistentListOf(), usageMeta?.fetchedAt)
        }
        val merged = statusSnapshot?.windows.orEmpty() + windows.filter {
            providers.keyOf(it.provider) == providers.keyOf(provider.wire) && it.accountId?.trim() == accountId
        }
        val seen = mutableSetOf<String>()
        val summaries = mutableListOf<AccountQuotaWindowSummary>()
        for (win in merged) {
            if (win.stale || win.status.equals("expired", ignoreCase = true) || win.status.equals("stale", ignoreCase = true)) {
                continue
            }
            val key = win.windowId.ifBlank { win.label }
            if (!seen.add(key)) continue
            val lowered = "${win.windowId} ${win.label}".lowercase()
            val displayLabel = when {
                "5h" in lowered || "five" in lowered || "session" in lowered -> "5시간 한도"
                "week" in lowered || "7d" in lowered -> "주간 한도"
                else -> win.label.ifBlank { win.windowId }
            }
            summaries += AccountQuotaWindowSummary(
                id = key,
                label = displayLabel,
                remainingPercent = AccountFailoverProjection.remainingPercentFromUsed(win.usedPercent),
                isLimited = win.status.equals("limited", ignoreCase = true),
                resetsAt = win.resetsAt?.trim()?.takeIf(String::isNotEmpty),
            )
        }
        val snapshotLimited = statusSnapshot?.status.equals("limited", ignoreCase = true)
        val isLimited = summaries.any { it.isLimited } || snapshotLimited
        val fallbackRemaining = statusSnapshot?.worstRemainingPercent?.roundToInt()?.coerceIn(0, 100)
        val primaryRemaining = summaries.firstOrNull()?.remainingPercent ?: fallbackRemaining
        val primaryReset = summaries.firstOrNull()?.resetsAt ?: statusSnapshot?.resetsAt?.trim()?.takeIf(String::isNotEmpty)
        return AccountQuotaResult(
            remainingPercent = primaryRemaining,
            isLimited = isLimited,
            resetsAt = primaryReset,
            windows = summaries.toImmutableList(),
            usageCheckedAt = usageMeta?.fetchedAt?.trim()?.takeIf(String::isNotEmpty),
        )
    }
}
