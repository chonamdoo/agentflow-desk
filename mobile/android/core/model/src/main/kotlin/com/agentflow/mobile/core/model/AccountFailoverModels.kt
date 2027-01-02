package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.time.Instant
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import java.util.Locale
import kotlinx.collections.immutable.*
import kotlin.math.roundToInt

@Immutable data class AccountQuotaWindowSummary(
    val id: String,
    val label: String,
    val remainingPercent: Int? = null,
    val isLimited: Boolean = false,
    val resetsAt: String? = null,
)

@Immutable data class ProviderAccountItem(
    val id: String,
    val provider: ProviderId,
    val label: String,
    val authMode: String,
    val enabled: Boolean,
    val priority: Int,
    val remainingPercent: Int? = null,
    val isLimited: Boolean = false,
    val resetsAt: String? = null,
    val quotaWindows: ImmutableList<AccountQuotaWindowSummary> = persistentListOf(),
    val usageCheckedAt: String? = null,
    val displayAlias: String? = null,
    val defaultDisplayNumber: Int? = null,
    val verificationState: String? = null,
    val isolationStatus: String? = null,
    val failureClass: String? = null,
    val lastCheckedAt: String? = null,
    val unavailableReason: String? = null,
    val providerName: String = provider.wire,
    val profileIsolation: String? = null,
) {
    val isSubscriptionCli: Boolean get() = authMode == "subscription_cli"
    val isApiKeyBilling: Boolean get() = authMode == "api_key"
    val isHostDefaultIsolation: Boolean
        get() = profileIsolation?.trim()?.equals("host_default", ignoreCase = true) == true
    val displayLabel: String
        get() = displayAlias?.trim()?.takeIf { it.isNotEmpty() }
            ?: defaultDisplayNumber?.let { "계정 $it" }
            ?: label.trim().takeIf { it.isNotEmpty() }
            ?: id
    val isVerified: Boolean
        get() = enabled && verificationState == "verified"
    val isBillingInactive: Boolean
        get() = failureClass?.trim().equals("billing_inactive", ignoreCase = true)
    val isSelectableForConversation: Boolean
        get() = isVerified && !isBillingInactive
    val isUsable: Boolean
        get() = enabled &&
            !isBillingInactive &&
            (isApiKeyBilling || isVerified) &&
            !isLimited &&
            remainingPercent != 0 &&
            quotaWindows.none { it.isLimited || it.remainingPercent == 0 }
}

@Immutable data class ProviderFailoverPolicyData(
    val ownerAutoRotate: Boolean = false,
    val proactiveSwitchRemainingPct: Int? = null,
    val backupAccountIds: ImmutableList<String> = persistentListOf(),
) {
    companion object {
        val PROACTIVE_SWITCH_RANGE = 1..50
    }
}

sealed interface OwnerRotationEdit {
    data class AutoRotate(val enabled: Boolean) : OwnerRotationEdit
    data class ProactiveThreshold(val remainingPct: Int?) : OwnerRotationEdit
}

@Immutable data class AccountFailoverSnapshot(
    val policies: ImmutableMap<ProviderId, ProviderFailoverPolicyData> = persistentMapOf(),
    val accounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
    val allowConversationAccountSwitch: Boolean = false,
    val providers: ProviderDirectory = ProviderDirectory(),
    val allowAccountManagement: Boolean = false,
    val accountCapabilitiesByProvider: ImmutableMap<ProviderId, ProviderAccountCapabilities> = persistentMapOf(),
)

@Immutable data class ProviderFailoverSlice(
    val provider: ProviderId,
    val providerName: String = provider.wire,
    val usesLogin: Boolean = true,
    val autoRotateSupported: Boolean = false,
    val policy: ProviderFailoverPolicyData = ProviderFailoverPolicyData(),
    val backupAccounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
    val availableAccounts: ImmutableList<ProviderAccountItem> = persistentListOf(),
    val isSaving: Boolean = false,
    val errorMessage: String? = null,
    val accountCapabilities: ProviderAccountCapabilities = ProviderAccountCapabilities.DEFAULT_DISABLED,
) {
    val allAccounts: ImmutableList<ProviderAccountItem>
        get() = (backupAccounts + availableAccounts).distinctBy { it.id }.toImmutableList()
    val rotatesAccounts: Boolean
        get() = autoRotateSupported && policy.ownerAutoRotate
    val usableAccountCount: Int
        get() = allAccounts.count { it.isUsable }
    val rotationAccountCount: Int
        get() = if (!rotatesAccounts) 0 else allAccounts.count {
            it.isUsable &&
                it.isSubscriptionCli &&
                it.isolationStatus == "isolated_verified" &&
                (policy.backupAccountIds.isEmpty() || it.id in policy.backupAccountIds)
        }
    val showsNoUsableAccounts: Boolean
        get() = usableAccountCount == 0 && allAccounts.any { it.isBillingInactive }
}

@Immutable data class AccountFailoverUiState(
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
    val slices: ImmutableList<ProviderFailoverSlice> = persistentListOf(),
    val allowConversationAccountSwitch: Boolean = false,
    val selectedNewChatAccounts: ImmutableMap<ProviderId, String> = persistentMapOf(),
    val allowAccountManagement: Boolean = false,
)

@Immutable data class AccountRecoveryBanner(
    val title: String,
    val detail: String,
    val actionLabel: String,
)

object AccountRecoveryClassifier {
    fun classify(
        account: ProviderAccountItem,
        billingInactiveDetail: String = AccountRotationCopy.BILLING_STOPPED,
    ): AccountRecoveryBanner? {
        val fullLabel = "${account.providerName} · ${account.displayLabel}"
        if (account.isBillingInactive) {
            return AccountRecoveryBanner(
                title = AccountRotationCopy.BILLING_INACTIVE_BADGE,
                detail = billingInactiveDetail,
                actionLabel = "다시 확인",
            )
        }
        return when (account.failureClass) {
            "mobile_unpaired" -> AccountRecoveryBanner(
                title = "이 기기의 연결이 해제됐어요",
                detail = "연결된 컴퓨터의 기기 연결 설정에서 다시 페어링하세요.",
                actionLabel = "기기 다시 연결",
            )
            "account_org_mismatch" -> AccountRecoveryBanner(
                title = "이 대화와 연결된 계정이 달라요",
                detail = "${fullLabel} 계정이 확인될 때까지 전송을 멈춥니다.",
                actionLabel = "원래 계정 확인",
            )
            "workspace_permission_denied", "model_restricted" -> AccountRecoveryBanner(
                title = "이 계정에는 요청한 작업 권한이 없어요",
                detail = "${fullLabel}의 권한을 확인하세요.",
                actionLabel = "권한 확인",
            )
            "cli_auth_expired" -> AccountRecoveryBanner(
                title = "${fullLabel}에 다시 로그인하세요",
                detail = "연결된 컴퓨터의 설정 → 프로바이더와 계정에서 공식 CLI 로그인을 마친 뒤 다시 확인하세요.",
                actionLabel = "다시 확인",
            )
            "host_disconnect", "auth_check_delayed", "network_error", "os_keychain_locked" -> AccountRecoveryBanner(
                title = "연결을 다시 확인하고 있어요",
                detail = "화면을 유지하며 확인이 끝날 때까지 전송하지 않습니다.",
                actionLabel = "다시 확인",
            )
            "subscription_limit_exhausted" -> AccountRecoveryBanner(
                title = "${fullLabel} 구독 한도에 도달했어요",
                detail = account.resetsAt?.let { "${it}에 초기화됩니다. 초기화 뒤 같은 계정으로 다시 시도하세요." }
                    ?: "초기화 시각은 미제공입니다. 초기화 뒤 같은 계정으로 다시 시도하세요.",
                actionLabel = "다시 확인",
            )
            "usage_api_failed" -> AccountRecoveryBanner(
                title = "지금은 사용량을 확인할 수 없어요",
                detail = (account.usageCheckedAt ?: account.lastCheckedAt)?.let { "마지막 사용량 확인 시각: $it" }
                    ?: "마지막 사용량 확인 시각 정보 없음",
                actionLabel = "다시 확인",
            )
            else -> when (account.verificationState) {
                "needs_login" -> AccountRecoveryBanner(
                    title = "${fullLabel}에 다시 로그인하세요",
                    detail = "연결된 컴퓨터에서 공식 CLI 로그인을 마친 뒤 다시 확인하세요.",
                    actionLabel = "다시 확인",
                )
                "unsupported" -> AccountRecoveryBanner(
                    title = "단일 호스트 로그인만 지원해요",
                    detail = "연결된 컴퓨터의 공식 CLI에서 단일 로그인 상태를 확인하세요.",
                    actionLabel = "다시 확인",
                )
                "unverified" -> AccountRecoveryBanner(
                    title = "계정 미확인",
                    detail = "연결된 컴퓨터에서 계정을 확인한 뒤 다시 확인하세요.",
                    actionLabel = "다시 확인",
                )
                else -> null
            }
        }
    }
}

object FailoverNoticeCopy {
    const val SECTION_TITLE = "연결 계정"
    const val HOST_MANAGED_TITLE = "연결된 컴퓨터에서 계정 로그인과 등록을 관리합니다"
    const val HOST_MANAGED_BODY = "모바일에는 CLI 자격 증명을 저장하지 않습니다. 호스트에서 허용된 경우에만 새 대화 계정을 수동으로 고를 수 있으며, 읽기 전용 기기는 항상 차단됩니다."
    const val OPEN_SETTINGS_LABEL = "연결 계정 보기"
    const val DISMISS_LABEL = "닫기"
    const val MANUAL_RETRY_NOTICE = "초기화 시각 이후 같은 계정으로 직접 다시 시도하거나 새 대화를 시작하세요."

    fun limitReachedBody(provider: String, resetsAt: String?): String {
        val reset = resetsAt?.trim()?.takeIf { it.isNotEmpty() }
        return if (reset != null) "${provider} 계정이 구독 한도에 도달했습니다. 초기화 예정 시각은 ${reset}입니다. ${MANUAL_RETRY_NOTICE}"
        else "${provider} 계정이 구독 한도에 도달했습니다. 초기화 시각은 미제공입니다. ${MANUAL_RETRY_NOTICE}"
    }

    fun quotaBadgeLabel(remainingPercent: Int?, isLimited: Boolean): String = when {
        isLimited -> "한도 도달 (0%)"
        remainingPercent != null -> "${remainingPercent}% 남음"
        else -> "정보 미제공"
    }
}

object AccountRotationCopy {
    const val TITLE = "구독 한도 시 자동 전환"
    const val SUMMARY = "한도가 차면 내 다른 계정으로 이어서 실행해요"
    const val THRESHOLD_TITLE = "미리 바꾸기"
    const val TERMS = "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다"
    const val PHONE_NOTICE = "휴대폰에서 시작한 일은 자동으로 전환하지 않아요. 한도가 차면 멈춰요."
    const val BILLING_INACTIVE_BADGE = "결제 중단"
    const val BILLING_STOPPED = "결제가 멈춰 쓸 수 없어요"
    const val NO_USABLE_ACCOUNTS = "사용 가능한 계정 없음"
    const val NO_USABLE_ACCOUNTS_BODY = "하던 일은 멈췄고 그대로 남아 있어요."
    private const val EXCLUDED = "자동 전환에서 제외됨"

    fun billingInactiveDetail(slice: ProviderFailoverSlice): String = when {
        !slice.rotatesAccounts -> BILLING_STOPPED
        slice.rotationAccountCount > 0 -> "$EXCLUDED · 남은 계정으로 실행"
        else -> EXCLUDED
    }

    fun sectionTitle(slice: ProviderFailoverSlice): String =
        if (slice.rotatesAccounts) "이어 쓸 계정" else "계정"

    fun thresholdLabel(remainingPct: Int?): String =
        remainingPct?.let { "잔여 $it%" } ?: "0% 도달 시"
}

object FailoverTimelineCopy {
    private const val UNKNOWN_ACCOUNT = "계정"

    fun appliesTo(event: DeskRealtimeEvent.ProviderFailover, sessionId: String): Boolean =
        event.scope == "session" && sessionId.isNotBlank() && event.targetId == sessionId

    fun line(
        event: DeskRealtimeEvent.ProviderFailover,
        nowMs: Long,
        zone: ZoneId = ZoneId.systemDefault(),
    ): String {
        val from = accountName(event.fromAccountLabel, event.fromProvider)
        if (event.reason == "all_exhausted") {
            val reset = localReset(event.resetsAt, nowMs, zone)?.let { " · $it 초기화" }.orEmpty()
            return "$from 한도 도달 · 전환할 계정 없음$reset"
        }
        val cause = when (event.reason) {
            "usage_limit_reached", "usage_limit_reached_next_turn_reseed" -> "$from 한도 도달"
            "proactive_threshold" -> "$from 한도 임박"
            "account_unavailable_fallback" -> "$from 사용 불가"
            "reseed_target_revalidated" -> "$from 다시 확인"
            else -> from
        }
        if (event.toProvider == null) return if (cause == from) "$from 상태가 바뀌었어요" else cause
        val to = accountName(event.toAccountLabel, event.toProvider)
        val target = "$to${directionParticle(to)} 이어서 실행"
        return if (cause == from && to == from) target else "$cause → $target"
    }

    private fun accountName(label: String?, provider: String?): String =
        label?.trim()?.takeIf { it.isNotEmpty() }
            ?: provider?.trim()?.takeIf { it.isNotEmpty() }
            ?: UNKNOWN_ACCOUNT

    private fun directionParticle(name: String): String {
        val last = name.last()
        val finalConsonant = if (last in '가'..'힣') (last - '가') % 28 else 0
        return if (finalConsonant == 0 || finalConsonant == 8) "로" else "으로"
    }

    private fun localReset(raw: String?, nowMs: Long, zone: ZoneId): String? {
        val at = try {
            OffsetDateTime.parse(raw?.trim() ?: return null).atZoneSameInstant(zone)
        } catch (_: DateTimeParseException) {
            return null
        }
        val isToday = at.toLocalDate() == Instant.ofEpochMilli(nowMs).atZone(zone).toLocalDate()
        return DateTimeFormatter.ofPattern(if (isToday) "HH:mm" else "M월 d일 HH:mm", Locale.KOREA).format(at)
    }
}

object AccountFailoverProjection {
    fun buildSlices(snapshot: AccountFailoverSnapshot, savingProviders: Set<ProviderId> = emptySet(), providerErrors: Map<ProviderId, String?> = emptyMap()): ImmutableList<ProviderFailoverSlice> =
        providersOf(snapshot).map { provider ->
            val providerAccounts = snapshot.accounts.filter { it.provider == provider }.sortedWith(
                compareBy<ProviderAccountItem>({ it.priority }, { it.defaultDisplayNumber ?: 0 }, { it.id }),
            )
            ProviderFailoverSlice(
                provider = provider,
                providerName = snapshot.providers.nameOf(provider),
                usesLogin = snapshot.providers.entry(provider.wire)?.usesLogin ?: true,
                autoRotateSupported = snapshot.accountCapabilitiesByProvider[provider]?.supportsMultiAccount == true,
                policy = snapshot.policies[provider] ?: ProviderFailoverPolicyData(),
                backupAccounts = persistentListOf(),
                availableAccounts = providerAccounts.toImmutableList(),
                isSaving = provider in savingProviders,
                errorMessage = providerErrors[provider],
                accountCapabilities = snapshot.providers.entry(provider.wire)?.accountCapabilities
                    ?: ProviderAccountCapabilities.DEFAULT_DISABLED,
            )
        }.toImmutableList()

    private fun providersOf(snapshot: AccountFailoverSnapshot): List<ProviderId> =
        (snapshot.providers.entries.map { it.id } + snapshot.accounts.map { it.provider }.sortedBy { it.wire }).distinct()

    fun remainingPercentFromUsed(usedPercent: Double?): Int? = usedPercent?.let { (100.0 - it).roundToInt().coerceIn(0, 100) }
}
