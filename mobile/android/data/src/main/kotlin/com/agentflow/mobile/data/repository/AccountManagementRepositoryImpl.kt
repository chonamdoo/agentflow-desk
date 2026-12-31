package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AccountImpact
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.AccountNameValidation
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LoginAttemptState
import com.agentflow.mobile.core.model.LoginInteraction
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ProviderLoginAttempt
import com.agentflow.mobile.core.network.api.AccountManagementApi
import com.agentflow.mobile.core.network.dto.LoginCommandRequestDto
import com.agentflow.mobile.core.network.dto.ProviderLoginSessionDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.AccountManagementRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.put

@Singleton
class AccountManagementRepositoryImpl @Inject constructor(
    profiles: HostConnectionRepository,
    registry: ActiveHostRegistry,
    private val api: AccountManagementApi,
    sessionExpiry: SessionExpiry,
    json: Json,
) : AccountManagementRepository {
    private val guard = ParityRequestGuard(profiles, registry, sessionExpiry, json)

    override suspend fun createAccount(host: HostProfile, provider: ProviderId, alias: String?): Result<Unit> =
        write(host) { binding ->
            val name = when (val validated = AccountNameRules.validate(alias, emptyList())) {
                is AccountNameValidation.Invalid -> throw ParityFailureException("invalid_account_name", validated.message)
                is AccountNameValidation.Valid -> validated.name
            }
            val body = buildJsonObject {
                put("providerKind", provider.wire)
                put("authMode", "subscription_cli")
                put("profileIsolation", "isolated_dir")
                put("label", name)
                put("displayAlias", name)
            }
            guard.unwrap(api.createAccount(binding, body), "계정을 추가하지 못했어요")
        }

    override suspend fun renameAccount(host: HostProfile, accountId: String, alias: String): Result<Unit> =
        write(host) { binding ->
            val body = buildJsonObject { put("displayAlias", alias.trim()) }
            guard.unwrap(api.updateAccount(binding, account(accountId), body), "이름을 바꾸지 못했어요")
        }

    override suspend fun setAccountEnabled(host: HostProfile, accountId: String, enabled: Boolean): Result<Unit> =
        write(host) { binding ->
            val body = buildJsonObject { put("enabled", enabled) }
            guard.unwrap(api.updateAccount(binding, account(accountId), body), "계정 상태를 바꾸지 못했어요")
        }

    override suspend fun reorderAccounts(host: HostProfile, orderedIds: List<String>): Result<Unit> =
        write(host) { binding ->
            val ids = orderedIds.map(::account)
            val body = buildJsonObject { put("orderedIds", buildJsonArray { ids.forEach { add(it) } }) }
            guard.unwrap(api.reorderAccounts(binding, body), "순서를 바꾸지 못했어요")
        }

    override suspend fun deleteAccount(host: HostProfile, accountId: String): Result<Unit> =
        write(host) { binding ->
            guard.unwrap(api.deleteAccount(binding, account(accountId)), "계정 연결을 해제하지 못했어요")
        }

    override suspend fun accountImpact(host: HostProfile, accountId: String): Result<AccountImpact> =
        guard.execute(host, write = true) { binding ->
            val dto = guard.unwrap(api.accountImpact(binding, account(accountId)), "영향 범위를 확인하지 못했어요")
            if (dto.accountId != accountId) {
                throw ParityFailureException("invalid_response", "요청한 계정의 응답이 아니에요.")
            }
            AccountImpact(
                projectNames = dto.affectedProjects.map { it.name }.toImmutableList(),
                scheduledJobCount = dto.affectedScheduledJobs.size,
                automationCount = dto.affectedAutomations.size,
                runningTurns = dto.blockingWork.runningTurns,
                pendingApprovals = dto.blockingWork.pendingApprovals,
                sessionCount = dto.preservedRecords.sessionCount,
                individualLogoutSupported = dto.capabilities.individualLogoutSupported,
                disconnectSupported = dto.capabilities.disconnectSupported,
            )
        }

    override suspend fun logoutAccount(host: HostProfile, accountId: String): Result<Unit> =
        write(host) { binding ->
            guard.unwrap(api.logoutAccount(binding, account(accountId)), "로그아웃하지 못했어요")
        }

    override suspend fun probeAccount(host: HostProfile, accountId: String): Result<Unit> =
        write(host) { binding ->
            guard.unwrap(api.probeAccount(binding, account(accountId)), "계정 상태를 확인하지 못했어요")
        }

    override suspend fun startLogin(host: HostProfile, accountId: String, requestId: String): Result<ProviderLoginAttempt> =
        login(host, accountId, LoginCommandRequestDto(action = "start", requestId = requestId))

    override suspend fun loginStatus(host: HostProfile, accountId: String, attemptId: String): Result<ProviderLoginAttempt> =
        login(host, accountId, LoginCommandRequestDto(action = "status", attemptId = attemptId))

    override suspend fun cancelLogin(host: HostProfile, accountId: String, attemptId: String): Result<ProviderLoginAttempt> =
        login(host, accountId, LoginCommandRequestDto(action = "cancel", attemptId = attemptId))

    private suspend fun write(host: HostProfile, call: suspend (HostBinding) -> Unit): Result<Unit> =
        guard.execute(host, write = true, call = call)

    private suspend fun login(
        host: HostProfile,
        accountId: String,
        request: LoginCommandRequestDto,
    ): Result<ProviderLoginAttempt> = guard.execute(host, write = true) { binding ->
        val dto = guard.unwrap(api.loginCommand(binding, account(accountId), request), "로그인을 진행하지 못했어요")
        map(dto, accountId)
    }

    private fun account(id: String): String = requireCleanId(id, "계정")

    private fun map(dto: ProviderLoginSessionDto, accountId: String): ProviderLoginAttempt {
        if (dto.attemptId.isBlank() || dto.accountId != accountId) {
            throw ParityFailureException("invalid_response", "로그인 응답을 확인할 수 없어요.")
        }
        return ProviderLoginAttempt(
            attemptId = dto.attemptId,
            accountId = dto.accountId,
            state = LoginAttemptState.entries.firstOrNull { it.name.equals(dto.state, ignoreCase = true) }
                ?: LoginAttemptState.UNKNOWN,
            interaction = LoginInteraction.entries.firstOrNull { it.name.equals(dto.interaction, ignoreCase = true) }
                ?: LoginInteraction.UNKNOWN,
            verified = dto.verificationState == "verified",
            deviceUserCode = dto.deviceUserCode?.trim()?.takeIf { it.isNotEmpty() },
            authorizationUrl = dto.authorizationUrl?.trim()?.takeIf { it.isNotEmpty() },
            message = dto.message?.trim()?.takeIf { it.isNotEmpty() },
        )
    }
}
