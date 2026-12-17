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
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.IOException
import javax.inject.Inject
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.serialization.SerializationException
import retrofit2.Response

class ReplyStyleRepositoryImpl @Inject constructor(
    private val profiles: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val expiry: SessionExpiry,
    private val snapshots: ReviewConfigApi,
    private val api: ReplyStyleApi,
) : ReplyStyleRepository {
    override suspend fun open(host: HostProfile): ReplyStyleSession? {
        val binding = registry.snapshot()?.binding ?: return null
        return access(host, binding)
    }

    private suspend fun access(
        host: HostProfile,
        binding: HostBinding,
        expected: ReplyStyleIdentity? = null,
        change: suspend (String) -> Boolean = { true },
    ): ReplyStyleSession? {
        suspend fun checkHost() {
            currentCoroutineContext().ensureActive()
            val endpoint = registry.snapshot()
            if (endpoint == null || endpoint.binding !== binding || endpoint.isRevoked ||
                endpoint.baseUrl != host.baseUrl || profiles.activeProfile.value != host ||
                expiry.isExpired(host) || !MobileScope.isMobileOwner(host.scope)
            ) throw IOException()
        }
        suspend fun <T> Response<T>.verified(): T {
            checkHost()
            if (code() == 401) expiry.expire(host)
            if (!isSuccessful) {
                errorBody()?.close()
                throw IOException()
            }
            return body() ?: throw IOException()
        }
        return try {
            checkHost()
            val capabilities = snapshots.snapshot(binding).verified().capabilities
            if (capabilities?.schema != 1 || capabilities.items["personal_assist.reply_style"]?.state != "available") return null
            val identity = api.context(binding).verified()
            if (!identity.valid || (expected != null && identity != expected)) return null
            if (!change(identity.accountId)) return null
            checkHost()
            val style = api.style(binding, identity.accountId).verified()
            if (!style.matches(identity) || api.context(binding).verified() != identity) return null
            object : ReplyStyleSession {
                override val count = style.examples.size
                override suspend fun save(text: String) = access(host, binding, identity) { account ->
                    canSave(text) && api.save(binding, SaveReplyStyleExample(account, text.trim())).verified().example.accountId == account
                }
                override suspend fun revoke() = access(host, binding, identity) { account ->
                    api.revoke(binding, ReplyStyleAccount(account)).verified().revoked
                }
            }
        } catch (_: IOException) {
            null
        } catch (_: SerializationException) {
            null
        }
    }
}
