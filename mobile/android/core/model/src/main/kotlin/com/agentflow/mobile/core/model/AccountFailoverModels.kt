package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.*
import kotlin.math.roundToInt

enum class AccountFailoverProvider(val wire: String, val displayName: String) {
    CLAUDE("claude", "Claude"),
    CODEX("codex", "Codex"),
    AGY("agy", "Antigravity");

    companion object {
        fun fromWire(raw: String?): AccountFailoverProvider? = when (raw?.trim()?.lowercase()) {
            "claude", "claude-code" -> CLAUDE
            "codex" -> CODEX
            "agy", "antigravity" -> AGY
            else -> null
        }
    }
}

@Immutable
data class ProviderAccountItem(
    val id: String,
    val provider: AccountFailoverProvider,
    val label: String,
    val authMode: String,
    val enabled: Boolean,
    val priority: Int,
    val remainingPercent: Int? = null,
    val isLimited: Boolean = false,
    val resetsAt: String? = null,
) {
    val isSubscriptionCli: Boolean get() = authMode == "subscription_cli"
    val displayLabel: String get() = label.ifBlank { id }
}

@Immutable
data class ProviderFailoverPolicyData(val autoSwitchOnLimit: Boolean = false, val backupAccountIds: ImmutableList<String> = persistentListOf())

@Immutable
data class AccountFailoverSnapshot(
    val policies: ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData> = persistentMapOf(),
    val accounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
)

@Immutable
data class ProviderFailoverSlice(
    val provider: AccountFailoverProvider,
    val autoSwitchOnLimit: Boolean = false,
    val backupAccounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
    val availableAccounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
    val isSaving: Boolean = false,
    val errorMessage: String? = null,
)

@Immutable
data class AccountFailoverUiState(
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
    val slices: ImmutableList<ProviderFailoverSlice> = AccountFailoverProjection.defaultSlices(),
)

object FailoverNoticeCopy {
    const val SECTION_TITLE = "프로바이더 계정 자동 전환"
    const val AUTO_SWITCH_LABEL = "한도 도달 시 백업 계정으로 자동 전환"
    const val FAILOVER_TOAST_TITLE = "사용 한도로 백업 계정으로 자동 전환했습니다"
    const val OPEN_SETTINGS_LABEL = "설정 열기"
    const val DISMISS_LABEL = "닫기"
    const val DO_NOT_ASK_AGAIN_NOTICE = "설정의 프로바이더 계정 화면에서 언제든 끌 수 있습니다. 자동 계정 전환은 각 프로바이더의 이용 정책과 충돌할 수 있으며, 계정 제한 위험은 사용자 본인 계정에 귀속됩니다."
    const val HANDOFF_NOTICE = "전환 시 최근 대화 맥락이 Desk 대화 기록에서 새 계정 또는 새 모델로 자동 전달됩니다."

    fun failoverToastBody(provider: String, fromAccount: String, toAccount: String, resetsAt: String?): String {
        val reset = resetsAt?.trim()?.takeIf { it.isNotEmpty() }
        return if (reset != null) "${provider}의 ${fromAccount} 계정이 사용 한도에 도달해 ${toAccount} 계정으로 이어서 실행합니다. (기존 계정 초기화 예정: ${reset}) 설정에서 자동 전환을 끌 수 있습니다."
        else "${provider}의 ${fromAccount} 계정이 사용 한도에 도달해 ${toAccount} 계정으로 이어서 실행합니다. 설정에서 자동 전환을 끌 수 있습니다."
    }

    fun allBackupsLimitedTitle(provider: String): String = "${provider} 백업 계정이 모두 사용 한도에 도달했습니다"

    fun allBackupsLimitedBody(provider: String, earliestResetsAt: String?): String {
        val reset = earliestResetsAt?.trim()?.takeIf { it.isNotEmpty() }
        return if (reset != null) "${provider}에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 가장 이른 초기화 예정 시각은 ${reset}입니다. 다른 프로바이더로 전환하거나 초기화 뒤 다시 시도해 주세요."
        else "${provider}에 설정한 백업 계정이 모두 사용 한도에 도달해 자동 전환을 멈췄습니다. 다른 프로바이더로 전환하거나 한도가 초기화된 뒤 다시 시도해 주세요."
    }

    fun doNotAskAgainLabel(provider: String): String = "다음에 묻지 않기 (${provider} 한도 도달 시 백업 계정으로 자동 전환)"

    fun quotaBadgeLabel(remainingPercent: Int?, isLimited: Boolean): String = when {
        isLimited -> "한도 도달"
        remainingPercent != null -> "잔여 ${remainingPercent}%"
        else -> "잔여량 미확인"
    }
}

object AccountFailoverProjection {
    fun defaultSlices(): ImmutableList<ProviderFailoverSlice> = AccountFailoverProvider.entries.map { ProviderFailoverSlice(provider = it) }.toImmutableList()

    fun buildSlices(snapshot: AccountFailoverSnapshot, savingProviders: Set<AccountFailoverProvider> = emptySet(), providerErrors: Map<AccountFailoverProvider, String?> = emptyMap()): ImmutableList<ProviderFailoverSlice> =
        AccountFailoverProvider.entries.map { provider ->
            val policy = snapshot.policies[provider] ?: ProviderFailoverPolicyData()
            val providerAccounts = snapshot.accounts.filter { it.provider == provider }.sortedWith(compareBy<ProviderAccountItem>({ it.priority }, { it.id }))
            val byId = providerAccounts.associateBy { it.id }
            val backups = policy.backupAccountIds.mapNotNull { byId[it] }
            val backupIdSet = backups.mapTo(HashSet()) { it.id }
            ProviderFailoverSlice(provider, policy.autoSwitchOnLimit, backups.toImmutableList(), providerAccounts.filter { it.id !in backupIdSet }.toImmutableList(), provider in savingProviders, providerErrors[provider])
        }.toImmutableList()

    fun remainingPercentFromUsed(usedPercent: Double?): Int? = usedPercent?.let { (100.0 - it).roundToInt().coerceIn(0, 100) }
}
