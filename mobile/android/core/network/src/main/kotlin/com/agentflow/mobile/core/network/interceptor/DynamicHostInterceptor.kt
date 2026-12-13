package com.agentflow.mobile.core.network.interceptor

import com.agentflow.mobile.core.model.TailscaleHostValidator
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.inject.Inject
import javax.inject.Singleton
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody

data class ActiveHostEndpoint(
    val baseUrl: String,
    val bearerToken: String?,
    val hostId: String? = null,
    val pairedAtEpochMs: Long = 0L,
) {
    val binding = HostBinding()
    private val revokedFlag = AtomicBoolean(false)

    val isRevoked: Boolean
        get() = revokedFlag.get()

    internal fun markRevoked(): Boolean = revokedFlag.compareAndSet(false, true)
}

class HostBinding internal constructor()

@Singleton
class ActiveHostRegistry @Inject constructor() {
    private val current = AtomicReference<ActiveHostEndpoint?>(null)
    private val invalidationListeners = CopyOnWriteArrayList<() -> Unit>()
    private val unauthorizedListeners = CopyOnWriteArrayList<(ActiveHostEndpoint) -> Unit>()

    fun update(
        baseUrl: String?,
        bearerToken: String?,
        hostId: String? = null,
        pairedAtEpochMs: Long = 0L,
        initiallyRevoked: Boolean = false,
    ) {
        var changed = false
        val hasSessionIdentity = bearerToken != null || hostId != null || pairedAtEpochMs != 0L
        current.updateAndGet { previous ->
            val next = if (baseUrl.isNullOrBlank()) {
                null
            } else if (
                previous != null &&
                hasSessionIdentity &&
                previous.baseUrl == baseUrl &&
                previous.bearerToken == bearerToken &&
                previous.hostId == hostId &&
                previous.pairedAtEpochMs == pairedAtEpochMs
            ) {
                if (initiallyRevoked) previous.markRevoked()
                previous
            } else {
                ActiveHostEndpoint(
                    baseUrl = baseUrl,
                    bearerToken = bearerToken,
                    hostId = hostId,
                    pairedAtEpochMs = pairedAtEpochMs,
                ).apply {
                    if (initiallyRevoked) markRevoked()
                }
            }
            changed = previous !== next
            next
        }
        if (changed) {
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
        if (!endpoint.markRevoked()) return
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

        if (isTargetOrigin && endpoint != null && endpoint.isRevoked && !endpoint.bearerToken.isNullOrBlank()) {
            return Response.Builder()
                .request(requestBuilder.build())
                .protocol(Protocol.HTTP_1_1)
                .code(401)
                .message("Unauthorized")
                .body(REVOKED_BODY_JSON.toResponseBody(JSON_MEDIA_TYPE))
                .build()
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
        private const val REVOKED_BODY_JSON = """{"error":{"code":"session_revoked","message":"Session revoked"}}"""
        private val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()
    }
}
