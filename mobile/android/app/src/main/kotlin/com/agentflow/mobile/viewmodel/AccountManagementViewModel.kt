package com.agentflow.mobile.viewmodel

import androidx.compose.runtime.Immutable
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.agentflow.mobile.core.model.AccountImpact
import com.agentflow.mobile.core.model.AccountManagementAccess
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.AccountNameValidation
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LoginAttemptState
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ProviderLoginAttempt
import com.agentflow.mobile.domain.repository.AccountManagementRepository
import com.agentflow.mobile.domain.repository.LoginCallbackRelayRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import dagger.hilt.android.lifecycle.HiltViewModel
import java.util.UUID
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

@Immutable
data class AccountManagementUiState(
    val enabled: Boolean = false,
    val busy: Boolean = false,
    val error: String? = null,
    val notice: String? = null,
    val revision: Long = 0L,
    val completed: Long = 0L,
    val impactAccountId: String? = null,
    val impact: AccountImpact? = null,
    val loginAccountId: String? = null,
    val login: ProviderLoginAttempt? = null,
    val relayBusy: Boolean = false,
    val relayNotice: String? = null,
    val relayError: String? = null,
    val denials: Long = 0L,
)

interface AccountManagementActions {
    fun clearMessages() {}
    fun createAccount(provider: ProviderId, alias: String) {}
    fun renameAccount(accountId: String, alias: String) {}
    fun setAccountEnabled(accountId: String, enabled: Boolean) {}
    fun reorderAccounts(orderedIds: List<String>) {}
    fun deleteAccount(accountId: String) {}
    fun logoutAccount(accountId: String) {}
    fun probeAccount(accountId: String) {}
    fun loadImpact(accountId: String) {}
    fun startLogin(accountId: String) {}
    fun cancelLogin() {}
    fun relayCallback(pasted: String) {}
}

@HiltViewModel
class AccountManagementViewModel internal constructor(
    private val repository: AccountManagementRepository,
    private val relayRepository: LoginCallbackRelayRepository,
    private val pollIntervalMs: Long,
    private val maxPolls: Int,
) : ViewModel(), AccountManagementActions {

    @Inject
    constructor(
        repository: AccountManagementRepository,
        relayRepository: LoginCallbackRelayRepository,
    ) : this(repository, relayRepository, POLL_INTERVAL_MS, MAX_POLLS)

    private data class Binding(
        val hostId: String,
        val baseUrl: String,
        val pairedAtEpochMs: Long,
        val scope: String,
    )

    private val mutableState = MutableStateFlow(AccountManagementUiState())
    val state: StateFlow<AccountManagementUiState> = mutableState.asStateFlow()

    private var host: HostProfile? = null
    private var binding: Binding? = null
    private var generation = 0L
    private var operationJob: Job? = null
    private var loginJob: Job? = null
    private var startJob: Job? = null
    private var loginSequence = 0L

    fun setAccess(nextHost: HostProfile?, hostAllows: Boolean) {
        val allowed = nextHost?.takeIf { AccountManagementAccess.allows(it.scope, hostAllows) }
        val nextBinding = allowed?.let { Binding(it.id, it.baseUrl, it.pairedAtEpochMs, it.scope) }
        if (nextBinding == binding) {
            host = allowed
            return
        }
        cancelLogin()
        host = allowed
        binding = nextBinding
        generation += 1L
        operationJob?.cancel()
        val previous = mutableState.value
        mutableState.value = AccountManagementUiState(
            enabled = allowed != null,
            denials = previous.denials,
            error = previous.error.takeIf { allowed != null && !previous.enabled && previous.denials > 0L },
        )
    }

    override fun clearMessages() {
        mutableState.update { it.copy(error = null, notice = null) }
    }

    override fun createAccount(provider: ProviderId, alias: String) {
        if (host == null) return
        when (val result = AccountNameRules.validate(alias, emptyList())) {
            is AccountNameValidation.Invalid -> {
                mutableState.update { it.copy(error = result.message, notice = null) }
            }
            is AccountNameValidation.Valid -> {
                mutate("계정을 추가했어요. 이어서 로그인해 주세요.") {
                    repository.createAccount(it, provider, result.name)
                }
            }
        }
    }

    override fun renameAccount(accountId: String, alias: String) {
        if (alias.isBlank()) return
        mutate("이름을 바꿨어요.") { repository.renameAccount(it, accountId, alias) }
    }

    override fun setAccountEnabled(accountId: String, enabled: Boolean) =
        mutate(if (enabled) "계정 사용을 켰어요." else "계정 사용을 껐어요.") {
            repository.setAccountEnabled(it, accountId, enabled)
        }

    override fun reorderAccounts(orderedIds: List<String>) =
        mutate("순서를 바꿨어요.") { repository.reorderAccounts(it, orderedIds) }

    override fun deleteAccount(accountId: String) =
        mutate("계정 연결을 해제했어요.") { repository.deleteAccount(it, accountId) }

    override fun logoutAccount(accountId: String) =
        mutate("로그아웃했어요.") { repository.logoutAccount(it, accountId) }

    override fun probeAccount(accountId: String) =
        mutate("계정 상태를 확인했어요.") { repository.probeAccount(it, accountId) }

    override fun loadImpact(accountId: String) {
        val target = host ?: return
        val expected = generation
        mutableState.update { it.copy(impactAccountId = accountId, impact = null, error = null, notice = null) }
        viewModelScope.launch {
            val result = repository.accountImpact(target, accountId)
            rethrowCancellation(result)
            if (expected != generation || mutableState.value.impactAccountId != accountId) return@launch
            if (revokeIfDenied(result.exceptionOrNull())) return@launch
            mutableState.update {
                it.copy(impact = result.getOrNull(), error = result.exceptionOrNull()?.message)
            }
        }
    }

    override fun startLogin(accountId: String) {
        val target = host ?: return
        loginJob?.cancel()
        loginSequence += 1L
        val sequence = loginSequence
        val previous = startJob
        mutableState.update {
            it.copy(
                loginAccountId = accountId,
                login = null,
                busy = true,
                error = null,
                notice = null,
                relayBusy = false,
                relayNotice = null,
                relayError = null,
            )
        }
        startJob = viewModelScope.launch {
            previous?.join()
            if (sequence != loginSequence) return@launch
            val started = repository.startLogin(target, accountId, UUID.randomUUID().toString())
            rethrowCancellation(started)
            val attempt = started.getOrNull()
            if (sequence != loginSequence) {
                if (attempt != null && !attempt.state.isTerminal) {
                    cancelAttempt(target, accountId, attempt.attemptId)
                } else {
                    revokeIfSameHostDenied(target, started.exceptionOrNull())
                }
                return@launch
            }
            if (revokeIfDenied(started.exceptionOrNull())) return@launch
            mutableState.update { it.copy(login = attempt, busy = false, error = started.exceptionOrNull()?.message) }
            if (attempt != null) loginJob = viewModelScope.launch { poll(target, accountId, attempt, sequence) }
        }
    }

    private suspend fun poll(target: HostProfile, accountId: String, first: ProviderLoginAttempt, sequence: Long) {
        var attempt = first
        var polls = 0
        while (!attempt.state.isTerminal && polls < maxPolls) {
            delay(pollIntervalMs)
            polls += 1
            val status = repository.loginStatus(target, accountId, attempt.attemptId)
            rethrowCancellation(status)
            if (sequence != loginSequence) return
            val next = status.getOrNull()
            if (next != null) {
                attempt = next
                mutableState.update { it.copy(login = next, error = null) }
            } else {
                val failure = status.exceptionOrNull()
                if (revokeIfDenied(failure)) return
                mutableState.update { it.copy(error = failure?.message) }
                if (isFinalFailure(failure)) return
            }
        }
        if (attempt.state == LoginAttemptState.SUCCEEDED && attempt.verified) {
            mutableState.update { it.copy(notice = "로그인을 확인했어요.", revision = it.revision + 1) }
        } else if (attempt.state.isTerminal) {
            mutableState.update {
                it.copy(error = attempt.message ?: "로그인을 확인하지 못했어요.", revision = it.revision + 1)
            }
        } else {
            mutableState.update { it.copy(error = "로그인 시간이 지났어요. 다시 시작해 주세요.") }
        }
    }

    override fun cancelLogin() {
        val current = mutableState.value
        val accountId = current.loginAccountId ?: return
        val attempt = current.login
        val target = host
        loginSequence += 1L
        loginJob?.cancel()
        loginJob = null
        mutableState.update {
            it.copy(
                loginAccountId = null,
                login = null,
                busy = false,
                error = null,
                notice = null,
                relayBusy = false,
                relayNotice = null,
                relayError = null,
            )
        }
        if (target == null || attempt == null || attempt.state.isTerminal) return
        val previous = startJob
        startJob = viewModelScope.launch {
            previous?.join()
            cancelAttempt(target, accountId, attempt.attemptId)
        }
    }

    private suspend fun cancelAttempt(target: HostProfile, accountId: String, attemptId: String) {
        val result = repository.cancelLogin(target, accountId, attemptId)
        rethrowCancellation(result)
        revokeIfSameHostDenied(target, result.exceptionOrNull())
    }

    private fun revokeIfSameHostDenied(target: HostProfile, failure: Throwable?) {
        if (host?.id == target.id) revokeIfDenied(failure)
    }

    private fun revokeIfDenied(failure: Throwable?): Boolean {
        if ((failure as? ParityFailureException)?.httpStatus != 403) return false
        loginSequence += 1L
        generation += 1L
        loginJob?.cancel()
        loginJob = null
        host = null
        binding = null
        val previous = mutableState.value
        mutableState.value = AccountManagementUiState(
            error = failure.message,
            revision = previous.revision,
            denials = previous.denials + 1L,
        )
        return true
    }

    override fun relayCallback(pasted: String) {
        val target = host ?: return
        val current = mutableState.value
        val attempt = current.login ?: return
        if (current.relayBusy || attempt.state != LoginAttemptState.AWAITING_USER || pasted.isBlank()) return
        val expected = generation
        mutableState.update { it.copy(relayBusy = true, relayNotice = null, relayError = null) }
        viewModelScope.launch {
            val result = relayRepository.relay(target, attempt.attemptId, pasted)
            rethrowCancellation(result)
            if (expected != generation || mutableState.value.login?.attemptId != attempt.attemptId) return@launch
            if (revokeIfDenied(result.exceptionOrNull())) return@launch
            mutableState.update {
                it.copy(
                    relayBusy = false,
                    relayNotice = if (result.isSuccess) "컴퓨터로 전달했어요. 확인을 기다려 주세요." else null,
                    relayError = result.exceptionOrNull()?.message,
                )
            }
        }
    }

    private fun mutate(successNotice: String, call: suspend (HostProfile) -> Result<Unit>) {
        val target = host ?: return
        if (mutableState.value.busy) return
        val expected = generation
        mutableState.update { it.copy(busy = true, error = null, notice = null) }
        operationJob = viewModelScope.launch {
            val result = call(target)
            rethrowCancellation(result)
            if (expected != generation) return@launch
            if (revokeIfDenied(result.exceptionOrNull())) return@launch
            mutableState.update {
                it.copy(
                    busy = false,
                    error = result.exceptionOrNull()?.message,
                    notice = successNotice.takeIf { result.isSuccess },
                    revision = it.revision + 1,
                    completed = if (result.isSuccess) it.completed + 1 else it.completed,
                )
            }
        }
    }

    private fun rethrowCancellation(result: Result<*>) {
        val failure = result.exceptionOrNull()
        if (failure is CancellationException) throw failure
    }

    private fun isFinalFailure(failure: Throwable?): Boolean {
        val status = (failure as? ParityFailureException)?.httpStatus
        return status != null && status in 400..499 && status != 408 && status != 429
    }

    companion object {
        const val POLL_INTERVAL_MS = 1_500L
        const val MAX_POLLS = 200
    }
}
