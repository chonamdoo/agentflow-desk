package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.BotHealthEntry
import com.agentflow.mobile.core.model.BotHealthStatus
import com.agentflow.mobile.core.model.BotSkillHealthSummary
import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.HealthStudioValidator
import com.agentflow.mobile.core.model.HealthWindowOption
import com.agentflow.mobile.core.model.HillClimbRunsReport
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OncallReproPlan
import com.agentflow.mobile.core.model.OncallReproRunsReport
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HealthStudioException
import com.agentflow.mobile.domain.repository.HealthStudioFailureKind
import com.agentflow.mobile.domain.repository.HealthStudioRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch

enum class HealthStudioTab(
    val labelKo: String,
    val testTag: String,
) {
    BOT_HEALTH("봇·스킬 상태", "health-studio-tab-health"),
    ONCALL_REPRO("문제 재현", "health-studio-tab-repro"),
    HILL_CLIMB("스킬 자동 개선", "health-studio-tab-hill-climb"),
}

enum class BotHealthFilter(
    val labelKo: String,
    val status: BotHealthStatus?,
    val testTag: String,
) {
    ALL("전체", null, "health-filter-all"),
    HEALTHY("정상", BotHealthStatus.HEALTHY, "health-filter-healthy"),
    DEGRADED("주의", BotHealthStatus.DEGRADED, "health-filter-degraded"),
    FAILING("실패", BotHealthStatus.FAILING, "health-filter-failing"),
    IDLE("쉬는 중", BotHealthStatus.IDLE, "health-filter-idle"),
}

@Immutable
data class ReproPlanFormState(
    val title: String = "",
    val incidentSummary: String = "",
    val errorLog: String = "",
    val surface: ReproSurface = ReproSurface.WEB,
    val baselineRef: String = CreateOncallReproPlanDraft.DEFAULT_BASELINE_REF,
    val targetRef: String = CreateOncallReproPlanDraft.DEFAULT_TARGET_REF,
    val affectedRoute: String = "",
    val validationError: String? = null,
    val submitError: String? = null,
    val isSubmitting: Boolean = false,
    val lastCreatedPlanId: String? = null,
) {
    fun toDraft(): CreateOncallReproPlanDraft = CreateOncallReproPlanDraft(
        title = title,
        incidentSummary = incidentSummary,
        errorLog = errorLog,
        surface = surface,
        baselineRef = baselineRef,
        targetRef = targetRef,
        affectedRoute = affectedRoute,
    )
}

@Immutable
data class HealthStudioUiState(
    val activeTab: HealthStudioTab = HealthStudioTab.BOT_HEALTH,
    val selectedWindow: HealthWindowOption = HealthWindowOption.DEFAULT,
    val botHealthFilter: BotHealthFilter = BotHealthFilter.ALL,
    val healthSummary: Loadable<BotSkillHealthSummary> = Loadable.Idle,
    val reproRuns: Loadable<OncallReproRunsReport> = Loadable.Idle,
    val reproCapabilityUnavailable: Boolean = false,
    val reproReadOnlyBlocked: Boolean = false,
    val selectedReproPlanId: String? = null,
    val hillClimbRuns: Loadable<HillClimbRunsReport> = Loadable.Idle,
    val form: ReproPlanFormState = ReproPlanFormState(),
    val isRefreshing: Boolean = false,
    val activeScope: String = "mobile:readonly",
) {
    val isReadOnlyScope: Boolean
        get() = !MobileScope.isMobileOwner(activeScope)

    val canCreateReproPlan: Boolean
        get() = MobileScope.isMobileOwner(activeScope) && !reproCapabilityUnavailable

    val filteredBots: List<BotHealthEntry>
        get() {
            val summary = (healthSummary as? Loadable.Loaded)?.value ?: return emptyList()
            val targetStatus = botHealthFilter.status ?: return summary.bots
            return summary.bots.filter { it.healthStatus == targetStatus }
        }

    val selectedReproPlan: OncallReproPlan?
        get() {
            val runs = (reproRuns as? Loadable.Loaded)?.value?.runs.orEmpty()
            if (runs.isEmpty()) return null
            return runs.firstOrNull { it.planId == selectedReproPlanId } ?: runs.first()
        }

    val awaitingApprovalCount: Int
        get() = (reproRuns as? Loadable.Loaded)?.value?.awaitingApproval ?: 0
}

@HiltViewModel
class HealthStudioViewModel @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val repository: HealthStudioRepository,
) : ViewModel() {

    private val mutableState = MutableStateFlow(
        HealthStudioUiState(
            activeScope = hostRepository.activeProfile.value?.scope ?: "mobile:readonly",
        ),
    )
    val state: StateFlow<HealthStudioUiState> = mutableState.asStateFlow()

    private val messageChannel = Channel<String>(Channel.BUFFERED)
    val messages: Flow<String> = messageChannel.receiveAsFlow()

    private var healthSummaryGen = 0L
    private var reproRunsGen = 0L
    private var hillClimbGen = 0L
    private var submitGen = 0L
    private var refreshGen = 0L

    private var healthSummaryJob: Job? = null
    private var reproRunsJob: Job? = null
    private var hillClimbJob: Job? = null
    private var submitJob: Job? = null
    private var refreshJob: Job? = null
    private var lastObservedHostId: String? = hostRepository.activeProfile.value?.id

    init {
        viewModelScope.launch {
            hostRepository.activeProfile.collect { profile ->
                val nextScope = profile?.scope ?: "mobile:readonly"
                val nextHostId = profile?.id
                if (nextHostId != lastObservedHostId) {
                    lastObservedHostId = nextHostId
                    invalidateInFlightRequests()
                    mutableState.value = HealthStudioUiState(activeScope = nextScope)
                } else {
                    mutableState.update { current ->
                        val becameOwner = MobileScope.isMobileOwner(nextScope)
                        val clearBlockedError = becameOwner && current.reproReadOnlyBlocked
                        current.copy(
                            activeScope = nextScope,
                            reproReadOnlyBlocked = if (becameOwner) false else current.reproReadOnlyBlocked,
                            form = if (clearBlockedError) current.form.copy(submitError = null) else current.form,
                        )
                    }
                }
            }
        }
    }

    fun selectTab(tab: HealthStudioTab) {
        mutableState.update { it.copy(activeTab = tab) }
    }

    fun selectBotHealthFilter(filter: BotHealthFilter) {
        mutableState.update { it.copy(botHealthFilter = filter) }
    }

    fun selectWindow(window: HealthWindowOption) {
        val current = mutableState.value
        if (current.selectedWindow == window && current.healthSummary is Loadable.Loaded) {
            return
        }
        mutableState.update { it.copy(selectedWindow = window) }
        loadHealthSummary(window = window, preserveExisting = false)
    }

    fun selectReproPlan(planId: String) {
        mutableState.update { it.copy(selectedReproPlanId = planId) }
    }

    fun updateTitle(value: String) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(title = value, validationError = null, submitError = null))
        }
    }

    fun updateIncidentSummary(value: String) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(incidentSummary = value, validationError = null, submitError = null))
        }
    }

    fun updateErrorLog(value: String) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(errorLog = value, validationError = null, submitError = null))
        }
    }

    fun updateSurface(surface: ReproSurface) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(surface = surface, validationError = null, submitError = null))
        }
    }

    fun updateBaselineRef(value: String) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(baselineRef = value, validationError = null, submitError = null))
        }
    }

    fun updateTargetRef(value: String) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(targetRef = value, validationError = null, submitError = null))
        }
    }

    fun updateAffectedRoute(value: String) {
        mutableState.update { current ->
            current.copy(form = current.form.copy(affectedRoute = value, validationError = null, submitError = null))
        }
    }

    fun loadAll(forceRefresh: Boolean = false) {
        if (hostRepository.activeProfile.value == null) return
        val current = mutableState.value
        val shouldLoadHealth = forceRefresh || (current.healthSummary !is Loadable.Loaded && current.healthSummary !is Loadable.Loading)
        val shouldLoadRepro = forceRefresh || (
            current.reproRuns !is Loadable.Loaded &&
                current.reproRuns !is Loadable.Loading &&
                !current.reproCapabilityUnavailable
            )
        val shouldLoadHill = forceRefresh || (current.hillClimbRuns !is Loadable.Loaded && current.hillClimbRuns !is Loadable.Loading)

        if (!shouldLoadHealth && !shouldLoadRepro && !shouldLoadHill) return

        val gen = ++refreshGen
        refreshJob?.cancel()
        if (forceRefresh) {
            mutableState.update { it.copy(isRefreshing = true) }
        }
        refreshJob = viewModelScope.launch {
            val jobs = buildList {
                if (shouldLoadHealth) {
                    add(launchHealthSummary(current.selectedWindow, preserveExisting = forceRefresh))
                }
                if (shouldLoadRepro) {
                    add(launchReproRuns(preserveExisting = forceRefresh))
                }
                if (shouldLoadHill) {
                    add(launchHillClimbRuns(preserveExisting = forceRefresh))
                }
            }
            jobs.joinAll()
            if (gen == refreshGen) {
                mutableState.update { it.copy(isRefreshing = false) }
            }
        }
    }

    fun loadHealthSummary(
        window: HealthWindowOption = mutableState.value.selectedWindow,
        preserveExisting: Boolean = false,
    ) {
        if (hostRepository.activeProfile.value == null) return
        launchHealthSummary(window = window, preserveExisting = preserveExisting)
    }

    fun loadReproRuns(preserveExisting: Boolean = false) {
        if (hostRepository.activeProfile.value == null) return
        launchReproRuns(preserveExisting = preserveExisting)
    }

    fun loadHillClimbRuns(preserveExisting: Boolean = false) {
        if (hostRepository.activeProfile.value == null) return
        launchHillClimbRuns(preserveExisting = preserveExisting)
    }

    fun submitReproPlan() {
        val current = mutableState.value
        if (current.form.isSubmitting) return

        if (current.isReadOnlyScope) {
            val message = "보기 전용 권한에서는 재현 계획 초안을 만들 수 없습니다."
            mutableState.update {
                it.copy(
                    reproReadOnlyBlocked = true,
                    form = it.form.copy(submitError = message, validationError = null),
                )
            }
            messageChannel.trySend(message)
            return
        }

        if (current.reproCapabilityUnavailable) {
            val message = "현재 호스트에서 문제 재현 기능이 꺼져 있습니다. 데스크톱 설정에서 기능을 켠 뒤 다시 시도해 주세요."
            mutableState.update {
                it.copy(form = it.form.copy(submitError = message, validationError = null))
            }
            messageChannel.trySend(message)
            return
        }

        val draft = current.form.toDraft()
        val validationError = HealthStudioValidator.validateReproPlanDraft(draft)
        if (validationError != null) {
            mutableState.update {
                it.copy(form = it.form.copy(validationError = validationError, submitError = null))
            }
            return
        }

        val gen = ++submitGen
        submitJob?.cancel()
        mutableState.update {
            it.copy(
                form = it.form.copy(
                    isSubmitting = true,
                    validationError = null,
                    submitError = null,
                ),
            )
        }

        submitJob = viewModelScope.launch {
            val result = repository.createOncallReproPlan(draft)
            if (gen != submitGen) return@launch
            result.onSuccess { created ->
                mutableState.update { state ->
                    state.copy(
                        reproCapabilityUnavailable = false,
                        reproReadOnlyBlocked = false,
                        selectedReproPlanId = created.planId,
                        form = state.form.copy(
                            title = "",
                            incidentSummary = "",
                            errorLog = "",
                            affectedRoute = "",
                            validationError = null,
                            submitError = null,
                            isSubmitting = false,
                            lastCreatedPlanId = created.planId,
                        ),
                    )
                }
                messageChannel.trySend("재현 계획 초안을 만들었습니다. 맥 데스크톱에서 소유자 승인을 진행해 주세요.")
                launchReproRuns(preserveExisting = true)
            }.onFailure { error ->
                val studioError = error as? HealthStudioException
                val capabilityOff = studioError?.kind == HealthStudioFailureKind.CAPABILITY_UNAVAILABLE
                val forbidden = studioError?.kind == HealthStudioFailureKind.FORBIDDEN
                val message = userFacingErrorMessage(error, "재현 계획을 만들지 못했습니다.")
                mutableState.update { state ->
                    state.copy(
                        reproCapabilityUnavailable = state.reproCapabilityUnavailable || capabilityOff,
                        reproReadOnlyBlocked = state.reproReadOnlyBlocked || forbidden,
                        form = state.form.copy(
                            isSubmitting = false,
                            submitError = message,
                        ),
                    )
                }
                messageChannel.trySend(message)
            }
        }
    }

    private fun launchHealthSummary(window: HealthWindowOption, preserveExisting: Boolean): Job {
        val gen = ++healthSummaryGen
        healthSummaryJob?.cancel()
        if (!preserveExisting || mutableState.value.healthSummary !is Loadable.Loaded) {
            mutableState.update { it.copy(healthSummary = Loadable.Loading) }
        }
        val job = viewModelScope.launch {
            val result = repository.fetchBotSkillHealthSummary(days = window.days)
            if (gen != healthSummaryGen) return@launch
            result.onSuccess { report ->
                mutableState.update { it.copy(healthSummary = Loadable.Loaded(report)) }
            }.onFailure { error ->
                mutableState.update {
                    it.copy(healthSummary = Loadable.Failed(userFacingErrorMessage(error, "봇·스킬 상태 정보를 불러오지 못했습니다.")))
                }
            }
        }
        healthSummaryJob = job
        return job
    }

    private fun launchReproRuns(preserveExisting: Boolean): Job {
        val gen = ++reproRunsGen
        reproRunsJob?.cancel()
        if (!preserveExisting || mutableState.value.reproRuns !is Loadable.Loaded) {
            mutableState.update { it.copy(reproRuns = Loadable.Loading) }
        }
        val job = viewModelScope.launch {
            val result = repository.fetchOncallReproRuns()
            if (gen != reproRunsGen) return@launch
            result.onSuccess { report ->
                mutableState.update { current ->
                    val resolvedSelection = current.selectedReproPlanId
                        ?.takeIf { id -> report.runs.any { it.planId == id } }
                        ?: report.runs.firstOrNull()?.planId
                    val isOwner = MobileScope.isMobileOwner(current.activeScope)
                    val clearBlockedError = isOwner && current.reproReadOnlyBlocked
                    current.copy(
                        reproRuns = Loadable.Loaded(report),
                        reproCapabilityUnavailable = false,
                        reproReadOnlyBlocked = if (isOwner) false else current.reproReadOnlyBlocked,
                        form = if (clearBlockedError) current.form.copy(submitError = null) else current.form,
                        selectedReproPlanId = resolvedSelection,
                    )
                }
            }.onFailure { error ->
                val studioError = error as? HealthStudioException
                val capabilityOff = studioError?.kind == HealthStudioFailureKind.CAPABILITY_UNAVAILABLE
                val forbidden = studioError?.kind == HealthStudioFailureKind.FORBIDDEN
                mutableState.update { current ->
                    current.copy(
                        reproRuns = Loadable.Failed(userFacingErrorMessage(error, "점검 계획 목록을 불러오지 못했습니다.")),
                        reproCapabilityUnavailable = capabilityOff,
                        reproReadOnlyBlocked = current.reproReadOnlyBlocked || forbidden,
                    )
                }
            }
        }
        reproRunsJob = job
        return job
    }

    private fun launchHillClimbRuns(preserveExisting: Boolean): Job {
        val gen = ++hillClimbGen
        hillClimbJob?.cancel()
        if (!preserveExisting || mutableState.value.hillClimbRuns !is Loadable.Loaded) {
            mutableState.update { it.copy(hillClimbRuns = Loadable.Loading) }
        }
        val job = viewModelScope.launch {
            val result = repository.fetchHillClimbRuns()
            if (gen != hillClimbGen) return@launch
            result.onSuccess { report ->
                mutableState.update { it.copy(hillClimbRuns = Loadable.Loaded(report)) }
            }.onFailure { error ->
                mutableState.update {
                    it.copy(hillClimbRuns = Loadable.Failed(userFacingErrorMessage(error, "스킬 자동 개선 시험 기록을 불러오지 못했습니다.")))
                }
            }
        }
        hillClimbJob = job
        return job
    }

    private fun invalidateInFlightRequests() {
        healthSummaryGen++
        reproRunsGen++
        hillClimbGen++
        submitGen++
        refreshGen++
        healthSummaryJob?.cancel()
        reproRunsJob?.cancel()
        hillClimbJob?.cancel()
        submitJob?.cancel()
        refreshJob?.cancel()
    }

    private fun userFacingErrorMessage(error: Throwable, fallback: String): String = when (error) {
        is HealthStudioException -> error.message
        is com.agentflow.mobile.domain.repository.HostNotConnectedException -> error.message ?: fallback
        is com.agentflow.mobile.domain.repository.UnauthorizedSessionException -> error.message ?: fallback
        else -> fallback
    }
}
