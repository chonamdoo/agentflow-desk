package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.AccountImpact
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.model.ProviderLoginAttempt

interface AccountManagementRepository {
    suspend fun createAccount(host: HostProfile, provider: ProviderId, alias: String?): Result<Unit>
    suspend fun renameAccount(host: HostProfile, accountId: String, alias: String): Result<Unit>
    suspend fun setAccountEnabled(host: HostProfile, accountId: String, enabled: Boolean): Result<Unit>
    suspend fun reorderAccounts(host: HostProfile, orderedIds: List<String>): Result<Unit>
    suspend fun deleteAccount(host: HostProfile, accountId: String): Result<Unit>
    suspend fun accountImpact(host: HostProfile, accountId: String): Result<AccountImpact>
    suspend fun logoutAccount(host: HostProfile, accountId: String): Result<Unit>
    suspend fun probeAccount(host: HostProfile, accountId: String): Result<Unit>
    suspend fun startLogin(host: HostProfile, accountId: String, requestId: String): Result<ProviderLoginAttempt>
    suspend fun loginStatus(host: HostProfile, accountId: String, attemptId: String): Result<ProviderLoginAttempt>
    suspend fun cancelLogin(host: HostProfile, accountId: String, attemptId: String): Result<ProviderLoginAttempt>
}

interface LoginCallbackRelayRepository {
    suspend fun relay(host: HostProfile, attemptId: String, pasted: String): Result<Unit>
}
