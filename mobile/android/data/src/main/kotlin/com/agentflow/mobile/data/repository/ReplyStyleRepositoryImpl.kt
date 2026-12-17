package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleApi
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReviewConfigApi
import com.agentflow.mobile.core.network.api.SaveReplyStyleExample
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ReplyStyleRepository
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.IOException
import javax.inject.Inject
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.serialization.SerializationException
import retrofit2.Response

internal fun styleFailure(status: Int, saving: Boolean): ReplyStyleResult = when (status) {
    401, 403 -> ReplyStyleResult.Denied
    400, 422 -> if (saving) ReplyStyleResult.Rejected else ReplyStyleResult.Retry
    else -> ReplyStyleResult.Retry
}

private class ReplyStyleFailure(val result: ReplyStyleResult) : Exception()

class ReplyStyleRepositoryImpl @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val expiry: SessionExpiry,
    private val snapshots: ReviewConfigApi,
    private val api: ReplyStyleApi,
) : ReplyStyleRepository {
    override fun onInvalidation(block: () -> Unit) = registry.addInvalidationListener(block)

    override suspend fun open(host: HostProfile): ReplyStyleResult {
        val binding = registry.snapshot()?.binding ?: return ReplyStyleResult.Denied
        return access(host, binding)
    }

    private suspend fun access(
        host: HostProfile,
        binding: HostBinding,
        expected: ReplyStyleIdentity? = null,
        change: suspend (String) -> Boolean = { true },
    ): ReplyStyleResult {
        suspend fun checkHost() {
            currentCoroutineContext().ensureActive()
            val endpoint = registry.snapshot()
            if (endpoint == null || endpoint.binding !== binding || endpoint.isRevoked ||
                endpoint.baseUrl != host.baseUrl || profiles.activeProfile.value != host ||
                expiry.isExpired(host) || !MobileScope.isMobileOwner(host.scope)
            ) throw ReplyStyleFailure(ReplyStyleResult.Denied)
        }
        suspend fun <T> Response<T>.verified(saving: Boolean = false): T {
            checkHost()
            if (code() == 401) expiry.expire(host)
            if (!isSuccessful) {
                errorBody()?.close()
                throw ReplyStyleFailure(styleFailure(code(), saving))
            }
            return body() ?: throw IOException()
        }
        suspend fun attempt(): ReplyStyleResult {
            checkHost()
            val capabilities = snapshots.snapshot(binding).verified().capabilities
            if (capabilities?.schema != 1 || capabilities.items["personal_assist.reply_style"]?.state != "available") return if (expected == null) ReplyStyleResult.Denied else ReplyStyleResult.Retry
            val identity = api.context(binding).verified()
            if (!identity.valid || (expected != null && identity != expected)) return ReplyStyleResult.Denied
            try {
                if (!change(identity.accountId)) return ReplyStyleResult.Denied
            } catch (failure: ReplyStyleFailure) {
                if (failure.result != ReplyStyleResult.Rejected) throw failure
                checkHost()
                if (api.context(binding).verified() != identity) return ReplyStyleResult.Denied
                return ReplyStyleResult.Rejected
            }
            checkHost()
            val style = api.style(binding, identity.accountId).verified()
            if (!style.matches(identity) || api.context(binding).verified() != identity) return ReplyStyleResult.Denied
            return ReplyStyleResult.Ready(object : ReplyStyleSession {
                override val count = style.examples.size
                override suspend fun save(text: String) = access(host, binding, identity) { account ->
                    if (!canSave(text)) throw ReplyStyleFailure(ReplyStyleResult.Rejected)
                    api.save(binding, SaveReplyStyleExample(account, text.trim()))
                        .verified(saving = true).example.accountId == account
                }
                override suspend fun revoke() = access(host, binding, identity) { account ->
                    if (!api.revoke(binding, ReplyStyleAccount(account)).verified().revoked) throw IOException()
                    true
                }
            })
        }
        return try {
            attempt()
        } catch (failure: ReplyStyleFailure) {
            failure.result
        } catch (_: IOException) {
            ReplyStyleResult.Retry
        } catch (_: SerializationException) {
            ReplyStyleResult.Retry
        }
    }
}
