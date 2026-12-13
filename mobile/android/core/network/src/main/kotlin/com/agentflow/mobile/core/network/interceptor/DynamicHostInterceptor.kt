package com.agentflow.mobile.core.network.interceptor

import com.agentflow.mobile.core.model.TailscaleHostValidator
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicReference
import javax.inject.Inject
import javax.inject.Singleton
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.Response

data class ActiveHostEndpoint(
    val baseUrl: String,
    val bearerToken: String?,
) {
    val binding = HostBinding()
}

class HostBinding internal constructor()

@Singleton
class ActiveHostRegistry @Inject constructor() {
    private val current = AtomicReference<ActiveHostEndpoint?>(null)
    private val invalidationListeners = CopyOnWriteArrayList<() -> Unit>()
    private val unauthorizedListeners = CopyOnWriteArrayList<(ActiveHostEndpoint) -> Unit>()

    fun update(baseUrl: String?, bearerToken: String?) {
        val next = if (baseUrl.isNullOrBlank()) {
            null
        } else {
            ActiveHostEndpoint(baseUrl = baseUrl, bearerToken = bearerToken)
        }
        val previous = current.getAndSet(next)
        if (previous != next) {
            notifyInvalidated()
        }
    }

    fun snapshot(): ActiveHostEndpoint? = current.get()

    fun addInvalidationListener(listener: () -> Unit): () -> Unit {
        invalidationListeners.add(listener)
        return { invalidationListeners.remove(listener) }
    }

    fun addUnauthorizedListener(listener: (ActiveHostEndpoint) -> Unit): () -> Unit {
        unauthorizedListeners.add(listener)
        return { unauthorizedListeners.remove(listener) }
    }

    fun notifyUnauthorized(endpoint: ActiveHostEndpoint) {
        if (current.get() !== endpoint) return
        notifyInvalidated()
        unauthorizedListeners.forEach { listener -> listener(endpoint) }
    }

    private fun notifyInvalidated() {
        invalidationListeners.forEach { listener -> listener() }
    }
}

@Singleton
class DynamicHostInterceptor @Inject constructor(
    private val registry: ActiveHostRegistry,
) : Interceptor {

    fun bindConnectionEviction(onInvalidated: () -> Unit): () -> Unit =
        registry.addInvalidationListener(onInvalidated)

    override fun intercept(chain: Interceptor.Chain): Response {
        val original = chain.request()
        val endpoint = registry.snapshot()
        val expected = original.tag(HostBinding::class.java)
        if (expected != null && expected !== endpoint?.binding) throw java.io.IOException(HOST_BINDING_CHANGED_MESSAGE)
        val targetBase = endpoint?.baseUrl?.toHttpUrlOrNull()

        val requestBuilder = original.newBuilder()
        var effectiveUrl: HttpUrl = original.url
        val isTargetOrigin: Boolean

        if (original.url.host == PLACEHOLDER_HOST) {
            if (targetBase != null) {
                val rewrittenUrl = original.url.newBuilder()
                    .scheme(targetBase.scheme)
                    .host(targetBase.host)
                    .port(targetBase.port)
                    .build()
                requestBuilder.url(rewrittenUrl)
                effectiveUrl = rewrittenUrl
                isTargetOrigin = true
            } else {
                isTargetOrigin = false
            }
        } else {
            isTargetOrigin = targetBase != null &&
                original.url.scheme == targetBase.scheme &&
                original.url.host == targetBase.host &&
                original.url.port == targetBase.port
        }

        val secureTransport = TailscaleHostValidator.isSecureForBearer(effectiveUrl.scheme, effectiveUrl.host)
        val existingAuth = original.header("Authorization")

        if (!existingAuth.isNullOrBlank()) {
            if (!secureTransport && existingAuth.trim().startsWith("Bearer ", ignoreCase = true)) {
                requestBuilder.removeHeader("Authorization")
            }
        } else if (isTargetOrigin && secureTransport && !endpoint?.bearerToken.isNullOrBlank()) {
            requestBuilder.header("Authorization", "Bearer ${endpoint?.bearerToken}")
        }

        val response = chain.proceed(requestBuilder.build())
        if (isTargetOrigin && endpoint != null && !endpoint.bearerToken.isNullOrBlank() && response.code == 401) {
            registry.notifyUnauthorized(endpoint)
        }
        return response
    }

    companion object {
        const val PLACEHOLDER_HOST = "agentflow.local"
        const val PLACEHOLDER_BASE_URL = "https://agentflow.local/"
        const val HOST_BINDING_CHANGED_MESSAGE = "호스트 연결이 바뀌었습니다"
    }
}
