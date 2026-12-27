package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

@Immutable
data class ReviewCandidate(
    val provider: String,
    val accountId: String,
    val model: String? = null,
    val effort: String? = null,
)

@Immutable
data class ReviewPolicySlot(
    val id: String,
    val primary: ReviewCandidate,
    val backups: List<ReviewCandidate> = emptyList(),
)

@Immutable
data class ReviewPolicyDraft(
    val revision: String?,
    val parallel: Boolean,
    val maxRounds: Int,
    val slots: List<ReviewPolicySlot>,
)

@Immutable
data class ReviewModelOption(
    val id: String,
    val label: String? = null,
    val efforts: List<String> = emptyList(),
    val defaultEffort: String? = null,
)

@Immutable
data class ReviewAccountOption(val id: String, val label: String)

@Immutable
data class ReviewUnit(
    val provider: String,
    val usable: Boolean,
    val reason: String? = null,
    val disabled: Boolean = false,
    val loggedIn: Boolean? = null,
    val loginExpiresAt: String? = null,
    val accountCount: Int = 0,
    val accountIds: List<String>? = null,
    val accountLabels: List<String> = emptyList(),
)

@Immutable
data class ReviewDeclaredSlot(val provider: String, val model: String? = null, val effort: String? = null)

@Immutable
data class ReviewConfigStatus(
    val projectId: String,
    val supportsReviewConfig: Boolean = false,
    val supportsPolicyConfig: Boolean = false,
    val degradedReason: String? = null,
    val floor: String? = null,
    val required: Int? = null,
    val usableCount: Int? = null,
    val runnerMaxParallelCap: Int? = null,
    val effectiveMaxParallel: Int? = null,
    val independentProviderCount: Int? = null,
    val minRoundsCap: Int? = null,
    val maxRoundsCap: Int? = null,
    val revision: String? = null,
    val policy: ReviewPolicyDraft? = null,
    val hasExtendedPolicy: Boolean = false,
    val policyParseError: String? = null,
    val stackConflict: Boolean = false,
    val declaredSlots: List<ReviewDeclaredSlot> = emptyList(),
    val declaredMaxParallel: Int = 1,
    val units: List<ReviewUnit> = emptyList(),
    val availableModels: Map<String, List<ReviewModelOption>> = emptyMap(),
    val supportsEffort: Map<String, Boolean> = emptyMap(),
    val parseIssues: List<String> = emptyList(),
    val kitCapabilities: List<String> = emptyList(),
    val providers: ProviderDirectory = ProviderDirectory(),
)

@Immutable
data class ReviewAccountState(
    val id: String,
    val provider: String,
    val enabled: Boolean,
    val archived: Boolean,
    val authState: String? = null,
)

@Immutable
data class ReviewLimitWindow(
    val provider: String,
    val windowId: String,
    val status: String,
    val usedPercent: Double? = null,
    val resetsAt: String? = null,
    val stale: Boolean = false,
)

@Immutable
data class ReviewAttemptSignal(val provider: String, val status: String?, val verdict: String?)

enum class ReviewLifecycleKind { QUOTA_5H, QUOTA_WEEKLY, CANCELLED, AUTH_LOST, FAILING_OVER, HELD, REAUTH, RESUME, UNAVAILABLE }

@Immutable
data class ReviewLifecycleBadge(val kind: ReviewLifecycleKind, val label: String, val detail: String, val tone: StatusTone)

enum class ReviewSubscriptionTier { ZERO, SINGLE, MULTI }

@Immutable
data class ReviewSubscriptionSummary(val tier: ReviewSubscriptionTier, val label: String, val summary: String)

@Immutable
data class ReviewConfigError(
    val code: String,
    val title: String,
    val detail: String,
    val isConflict: Boolean,
    val isKitTooOld: Boolean,
)

enum class ReviewDirection { UP, DOWN }

object ReviewPolicyDrafts {

    private val AUTH_LOST_STATES = setOf("not_connected", "needs_login", "missing_key", "error")

    fun unitFor(status: ReviewConfigStatus, provider: String): ReviewUnit? =
        status.units.firstOrNull { status.providers.keyOf(it.provider) == status.providers.keyOf(provider) }

    fun accountOptions(unit: ReviewUnit?): List<ReviewAccountOption> {
        val ids = unit?.accountIds ?: return emptyList()
        val aligned = unit.accountLabels.size == ids.size
        return ids.mapIndexed { idx, id -> ReviewAccountOption(id, unit.accountLabels.getOrNull(idx)?.takeIf { aligned && it.isNotBlank() } ?: id) }
    }

    fun modelsFor(status: ReviewConfigStatus, provider: String): List<ReviewModelOption> =
        status.availableModels[status.providers.keyOf(provider)] ?: status.availableModels[provider] ?: emptyList()

    fun effortsFor(status: ReviewConfigStatus, provider: String, modelId: String?): List<String> {
        val key = status.providers.keyOf(provider)
        val supports = status.supportsEffort[key] ?: status.supportsEffort[provider] ?: false
        if (!supports) return emptyList()
        val models = modelsFor(status, key)
        val found = if (modelId != null) models.firstOrNull { it.id == modelId } else models.firstOrNull()
        return found?.efforts.orEmpty()
    }

    private fun defaultCandidate(status: ReviewConfigStatus, provider: String, preferredAccountId: String? = null): ReviewCandidate {
        val unit = unitFor(status, provider)
        val accounts = accountOptions(unit)
        val accountId = preferredAccountId?.takeIf { pref -> accounts.any { it.id == pref } }
            ?: accounts.firstOrNull()?.id
            ?: ""
        val firstModel = modelsFor(status, provider).firstOrNull()
        val efforts = effortsFor(status, provider, firstModel?.id)
        val effort = firstModel?.defaultEffort?.takeIf { it in efforts }
        return ReviewCandidate(unit?.provider ?: provider, accountId, firstModel?.id, effort)
    }

    private fun candidatePool(status: ReviewConfigStatus): List<ReviewUnit> =
        status.units.filter { it.usable }.ifEmpty { status.units }

    private fun defaultProviderForNewSlot(status: ReviewConfigStatus, existing: List<ReviewPolicySlot>): String {
        val pool = candidatePool(status)
        val used = existing.map { status.providers.keyOf(it.primary.provider) }.toSet()
        return pool.firstOrNull { status.providers.keyOf(it.provider) !in used }?.provider ?: pool.firstOrNull()?.provider.orEmpty()
    }

    private fun nextSlotId(existing: List<ReviewPolicySlot>): String {
        val used = existing.map { it.id }.toSet()
        return (1..existing.size + 1).map { "slot-$it" }.first { it !in used }
    }

    private fun clampRounds(status: ReviewConfigStatus, value: Int): Int {
        val min = status.minRoundsCap ?: return value
        val max = status.maxRoundsCap ?: return value
        return value.coerceIn(min, maxOf(min, max))
    }

    fun roundOptions(status: ReviewConfigStatus): List<Int> {
        val min = status.minRoundsCap ?: return emptyList()
        val max = status.maxRoundsCap ?: return emptyList()
        return (min..maxOf(min, max)).toList()
    }

    fun fromStatus(status: ReviewConfigStatus): ReviewPolicyDraft {
        val policy = status.policy
        if (policy != null && policy.slots.isNotEmpty()) {
            return policy.copy(revision = status.revision ?: policy.revision, maxRounds = clampRounds(status, policy.maxRounds))
        }
        val rounds = status.maxRoundsCap ?: status.minRoundsCap ?: 0
        if (status.declaredSlots.isNotEmpty()) {
            val slots = status.declaredSlots.mapIndexed { idx, declared ->
                val account = accountOptions(unitFor(status, declared.provider)).singleOrNull()?.id.orEmpty()
                ReviewPolicySlot("slot-${idx + 1}", ReviewCandidate(declared.provider, account, declared.model, declared.effort))
            }
            return ReviewPolicyDraft(status.revision, status.declaredMaxParallel > 1, rounds, slots)
        }
        return ReviewPolicyDraft(status.revision, false, rounds, emptyList())
    }

    fun parallelSelectable(status: ReviewConfigStatus): Boolean = usableSubscriptionCount(status) >= 1

    fun setParallel(draft: ReviewPolicyDraft, parallel: Boolean): ReviewPolicyDraft = draft.copy(parallel = parallel)

    fun setMaxRounds(draft: ReviewPolicyDraft, status: ReviewConfigStatus, rounds: Int): ReviewPolicyDraft =
        draft.copy(maxRounds = clampRounds(status, rounds))

    fun addSlot(draft: ReviewPolicyDraft, status: ReviewConfigStatus): ReviewPolicyDraft {
        val provider = defaultProviderForNewSlot(status, draft.slots)
        if (provider.isEmpty()) return draft
        val usedKeys = draft.slots.map { candidateKey(status, it.primary) }.toSet()
        val unused = accountOptions(unitFor(status, provider)).firstOrNull { "${status.providers.keyOf(provider)}:${it.id}" !in usedKeys }
        val slot = ReviewPolicySlot(nextSlotId(draft.slots), defaultCandidate(status, provider, unused?.id))
        return draft.copy(slots = draft.slots + slot)
    }

    fun removeSlot(draft: ReviewPolicyDraft, slotIndex: Int): ReviewPolicyDraft {
        if (draft.slots.size <= 1 || slotIndex !in draft.slots.indices) return draft
        return draft.copy(slots = draft.slots.filterIndexed { idx, _ -> idx != slotIndex })
    }

    fun patchCandidate(
        current: ReviewCandidate,
        status: ReviewConfigStatus,
        provider: String? = null,
        accountId: String? = null,
        model: String? = null,
        effort: String? = null,
    ): ReviewCandidate {
        val nextProvider = provider ?: current.provider
        if (status.providers.keyOf(nextProvider) != status.providers.keyOf(current.provider)) return defaultCandidate(status, nextProvider)
        val nextModel = (model ?: current.model)?.takeIf { it.isNotBlank() }
        val valid = effortsFor(status, nextProvider, nextModel)
        val nextEffort = (effort ?: current.effort)?.takeIf { it.isNotBlank() && it in valid }
        return ReviewCandidate(nextProvider, accountId ?: current.accountId, nextModel, nextEffort)
    }

    private fun mapSlot(draft: ReviewPolicyDraft, slotIndex: Int, transform: (ReviewPolicySlot) -> ReviewPolicySlot): ReviewPolicyDraft =
        draft.copy(slots = draft.slots.mapIndexed { idx, slot -> if (idx == slotIndex) transform(slot) else slot })

    fun updatePrimary(draft: ReviewPolicyDraft, slotIndex: Int, transform: (ReviewCandidate) -> ReviewCandidate): ReviewPolicyDraft =
        mapSlot(draft, slotIndex) { it.copy(primary = transform(it.primary)) }

    fun updateBackup(draft: ReviewPolicyDraft, slotIndex: Int, backupIndex: Int, transform: (ReviewCandidate) -> ReviewCandidate): ReviewPolicyDraft =
        mapSlot(draft, slotIndex) { slot -> slot.copy(backups = slot.backups.mapIndexed { idx, b -> if (idx == backupIndex) transform(b) else b }) }

    fun addBackup(draft: ReviewPolicyDraft, slotIndex: Int, status: ReviewConfigStatus): ReviewPolicyDraft {
        val target = draft.slots.getOrNull(slotIndex) ?: return draft
        val existing = (listOf(target.primary) + target.backups).map { candidateKey(status, it) }.toSet()
        val pool = candidatePool(status)
        val chosen = pool.firstNotNullOfOrNull { unit ->
            accountOptions(unit).firstOrNull { "${status.providers.keyOf(unit.provider)}:${it.id}" !in existing }
                ?.let { defaultCandidate(status, unit.provider, it.id) }
        } ?: defaultCandidate(status, pool.firstOrNull()?.provider ?: target.primary.provider)
        return mapSlot(draft, slotIndex) { it.copy(backups = it.backups + chosen) }
    }

    fun moveBackup(draft: ReviewPolicyDraft, slotIndex: Int, backupIndex: Int, direction: ReviewDirection): ReviewPolicyDraft {
        val slot = draft.slots.getOrNull(slotIndex) ?: return draft
        val swap = if (direction == ReviewDirection.UP) backupIndex - 1 else backupIndex + 1
        if (backupIndex !in slot.backups.indices || swap !in slot.backups.indices) return draft
        val next = slot.backups.toMutableList().also { list -> list[backupIndex] = slot.backups[swap]; list[swap] = slot.backups[backupIndex] }
        return mapSlot(draft, slotIndex) { it.copy(backups = next) }
    }

    fun removeBackup(draft: ReviewPolicyDraft, slotIndex: Int, backupIndex: Int): ReviewPolicyDraft =
        mapSlot(draft, slotIndex) { slot -> slot.copy(backups = slot.backups.filterIndexed { idx, _ -> idx != backupIndex }) }

    fun accountBlockers(draft: ReviewPolicyDraft, status: ReviewConfigStatus): List<String> = buildList {
        fun check(label: String, candidate: ReviewCandidate) {
            val allowed = accountOptions(unitFor(status, candidate.provider)).any { it.id == candidate.accountId }
            if (candidate.accountId.isBlank() || !allowed) add("$label (${candidate.provider})")
        }
        draft.slots.forEach { slot ->
            check(slot.id, slot.primary)
            slot.backups.forEachIndexed { idx, backup -> check("${slot.id} 대체 #${idx + 1}", backup) }
        }
    }

    fun usableSubscriptionCount(status: ReviewConfigStatus): Int =
        status.units.filter { it.usable }.sumOf { unit -> unit.accountIds?.size ?: 0 }

    fun subscriptionSummary(usableCount: Int): ReviewSubscriptionSummary = when {
        usableCount <= 0 -> ReviewSubscriptionSummary(
            ReviewSubscriptionTier.ZERO, "구독 0개",
            "사용 가능한 리뷰어 구독이 없습니다. 프로바이더 계정을 연결한 뒤 리뷰 정책을 저장하세요.",
        )
        usableCount == 1 -> ReviewSubscriptionSummary(
            ReviewSubscriptionTier.SINGLE, "단일 구독 (1개)",
            "단일 구독으로 순차 또는 단일 슬롯 리뷰를 구성할 수 있습니다. 단일 슬롯의 실제 동시성은 항상 1입니다.",
        )
        else -> ReviewSubscriptionSummary(
            ReviewSubscriptionTier.MULTI, "복수 구독 (${usableCount}개)",
            "복수 구독을 슬롯별 주 후보와 명시적 대체 후보로 배치해 병렬 리뷰를 실행할 수 있습니다.",
        )
    }

    fun lockReasons(status: ReviewConfigStatus): List<String> = buildList {
        if (!status.supportsPolicyConfig) add("프로젝트 kit가 afdesk/9 확장 정책을 지원하지 않아 저장이 잠겨 있습니다.")
        status.parseIssues.forEach { add("서버 응답 확인 필요: $it") }
        if (usableSubscriptionCount(status) == 0) add("사용 가능한 리뷰어 구독이 0개이므로 병렬 전환과 실행이 제한됩니다.")
        if (status.stackConflict) add("스택별 리뷰 정책이 서로 달라 통합 저장 전까지 af start가 거부됩니다.")
        status.policyParseError?.let { add("정책 해석 오류: $it") }
        status.degradedReason?.let { add("축소 상태 사유: $it") }
    }

    fun concurrencyNote(draft: ReviewPolicyDraft): String = when {
        draft.slots.size <= 1 -> "슬롯이 1개일 때는 병렬 켜짐 여부와 무관하게 실제 동시성 1로 실행됩니다."
        draft.parallel -> "병렬: 같은 커밋을 슬롯마다 독립 검토합니다. 실제 동시성은 저장 후 서버가 슬롯 수와 실행기 상한으로 정합니다."
        else -> "순차: 슬롯을 한 번에 하나씩 검토합니다. 검토를 생략하지 않습니다."
    }

    fun quorumLabel(status: ReviewConfigStatus): String {
        val floor = when (status.floor) {
            null -> "하한 미확인"
            "single" -> "단일 하한"
            "cross_provider" -> "교차 제공자 하한"
            else -> "하한 ${status.floor}"
        }
        val independent = status.independentProviderCount?.toString() ?: "미확인"
        val required = status.required?.toString() ?: "미확인"
        return "독립 제공자 $independent / 정족수 $required ($floor)"
    }

    private fun candidateKey(status: ReviewConfigStatus, candidate: ReviewCandidate) = "${status.providers.keyOf(candidate.provider)}:${candidate.accountId}"

    fun windowBadge(window: ReviewLimitWindow): ReviewLifecycleBadge? {
        val id = window.windowId.lowercase()
        val fiveHour = "5h" in id || "five" in id || "session" in id
        val weekly = "week" in id || "7d" in id
        if (!fiveHour && !weekly) return null
        val status = window.status.trim().lowercase()
        if (status == "ok" && !window.stale) return null
        val scope = if (fiveHour) "5시간" else "주간"
        val (state, tone) = when {
            window.stale -> "정보 오래됨" to StatusTone.IDLE
            status == "limited" -> "한도 소진" to StatusTone.FAILED
            status == "restricted" -> "한도 제한" to StatusTone.FAILED
            status == "warning" -> "한도 임박" to StatusTone.NEEDS
            status == "expired" -> "정보 만료" to StatusTone.IDLE
            else -> "한도 상태 미확인" to StatusTone.IDLE
        }
        val reset = window.resetsAt?.let { "다음 조회 기준 $it" } ?: "초기화 시각 미확인"
        val pct = window.usedPercent?.let { "${(100L - Math.round(it)).coerceIn(0L, 100L)}% 남음" } ?: "사용량 미확인"
        val detail = if (window.stale || status == "expired") "마지막 조회 값은 현재 한도를 보장하지 않습니다 · $pct" else "$pct · $reset"
        return ReviewLifecycleBadge(
            if (fiveHour) ReviewLifecycleKind.QUOTA_5H else ReviewLifecycleKind.QUOTA_WEEKLY,
            "$scope $state", detail, tone,
        )
    }

    fun lifecycleBadges(
        unit: ReviewUnit,
        accounts: List<ReviewAccountState>,
        windows: List<ReviewLimitWindow>,
        attempts: List<ReviewAttemptSignal>,
        providers: ProviderDirectory = ProviderDirectory(),
    ): List<ReviewLifecycleBadge> {
        val provider = providers.keyOf(unit.provider)
        val seen = mutableSetOf<ReviewLifecycleKind>()
        val badges = mutableListOf<ReviewLifecycleBadge>()
        fun push(badge: ReviewLifecycleBadge) {
            if (seen.add(badge.kind)) badges += badge
        }
        windows.filter { providers.keyOf(it.provider) == provider }.mapNotNull(::windowBadge).forEach(::push)
        val owned = accounts.filter { providers.keyOf(it.provider) == provider }
        if (owned.any { it.archived || !it.enabled }) {
            push(ReviewLifecycleBadge(ReviewLifecycleKind.CANCELLED, "취소·비활성 계정", "비활성화되었거나 해제된 계정으로 이전 응답은 채택되지 않습니다.", StatusTone.IDLE))
        }
        val authLost = unit.loggedIn == false || unit.reason == "logged_out" || unit.reason == "no_credential" ||
            owned.any { it.authState in AUTH_LOST_STATES }
        if (authLost) {
            push(ReviewLifecycleBadge(ReviewLifecycleKind.AUTH_LOST, "권한 상실", "인증이 해제되었거나 로그인 확인이 필요합니다. 재인증 후 새 시도로만 채택됩니다.", StatusTone.FAILED))
        } else if (owned.any { it.authState == "expiring" }) {
            push(ReviewLifecycleBadge(ReviewLifecycleKind.REAUTH, "재인증 필요", "로그인 만료가 임박해 재인증이 필요합니다.", StatusTone.NEEDS))
        }
        attempts.filter { providers.keyOf(it.provider) == provider }.forEach { attempt ->
            val token = "${attempt.status.orEmpty()} ${attempt.verdict.orEmpty()}".lowercase()
            when {
                "fallback" in token || "failover" in token ->
                    push(ReviewLifecycleBadge(ReviewLifecycleKind.FAILING_OVER, "대체 중", "지정된 대체 후보 순서대로 새 시도를 진행 중입니다.", StatusTone.RUNNING))
                "cancel" in token ->
                    push(ReviewLifecycleBadge(ReviewLifecycleKind.CANCELLED, "시도 취소됨", "취소된 시도는 승인으로 집계되지 않습니다.", StatusTone.IDLE))
                "hold" in token || "wait" in token ->
                    push(ReviewLifecycleBadge(ReviewLifecycleKind.HELD, "보류 중", "한도 확인 또는 대체 후보 대기로 보류 상태입니다.", StatusTone.NEEDS))
            }
        }
        if (badges.isEmpty() && unit.usable) {
            push(ReviewLifecycleBadge(ReviewLifecycleKind.RESUME, "재개·실행 가능", "소유자 계정과 샌드박스 조건이 확인되어 바로 검토할 수 있습니다.", StatusTone.DONE))
        } else if (badges.isEmpty()) {
            val key = unit.reason ?: if (unit.disabled) "disabled" else "unknown"
            val detail = when (key) {
                "disabled" -> "설정에서 비활성화된 프로바이더입니다."
                "not_pinned" -> "프로젝트 kit에 고정되지 않아 리뷰어로 실행할 수 없습니다."
                "no_launcher" -> "프로바이더 실행기(CLI)가 확인되지 않았습니다."
                "no_backend" -> "샌드박스 실행 백엔드가 준비되지 않았습니다."
                "unknown" -> "프로바이더 실행 가능 여부를 확인할 수 없습니다."
                else -> "리뷰어 실행 조건 미충족 ($key)."
            }
            push(ReviewLifecycleBadge(ReviewLifecycleKind.UNAVAILABLE, "사용 불가", detail, StatusTone.IDLE))
        }
        return badges
    }

    fun describeError(code: String, message: String): ReviewConfigError = when (code) {
        "kit_too_old" -> ReviewConfigError(code, "구버전 kit에서는 확장 리뷰 정책을 저장할 수 없습니다", "프로젝트 kit에 afdesk/9 지원이 필요합니다.", isConflict = false, isKitTooOld = true)
        "review_revision_conflict" -> ReviewConfigError(code, "다른 기기나 세션에서 리뷰 정책이 먼저 변경되었습니다", "입력 중인 초안은 덮어쓰지 않고 유지했습니다. 최신 정책을 다시 불러온 뒤 반영하세요.", isConflict = true, isKitTooOld = false)
        "stack_conflict" -> ReviewConfigError(code, "스택별 리뷰 정책이 서로 다릅니다", "모든 스택이 같은 정책을 가리키도록 최신 정책을 확인한 뒤 전체 정책을 다시 저장하세요.", isConflict = true, isKitTooOld = false)
        "saved_policy_unconfirmed" -> ReviewConfigError(code, "저장 응답에서 정책을 확인할 수 없습니다", "저장 성공으로 표시하지 않았습니다. 최신 정책을 다시 불러와 확인하세요.", isConflict = true, isKitTooOld = false)
        "review_policy_required" -> ReviewConfigError(code, "확장 정책을 지원하는 실행기가 필요합니다", message, isConflict = false, isKitTooOld = true)
        "unauthorized_account" -> ReviewConfigError(code, "허용되지 않은 계정입니다", "소유자에게 허용된 실행기 계정만 선택할 수 있습니다.", isConflict = false, isKitTooOld = false)
        "duplicate_primary_candidate", "duplicate_slot_candidate", "duplicate_slot_id" ->
            ReviewConfigError(code, "중복된 슬롯 또는 리뷰어 후보가 있습니다", message, isConflict = false, isKitTooOld = false)
        "unsupported_combination", "invalid_model", "invalid_effort" ->
            ReviewConfigError(code, "실행기에서 지원하지 않는 모델 또는 추론 강도 조합입니다", message, isConflict = false, isKitTooOld = false)
        else -> ReviewConfigError(code, "리뷰 정책을 저장하지 못했습니다", message, isConflict = false, isKitTooOld = false)
    }
}
