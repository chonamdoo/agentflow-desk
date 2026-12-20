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
class RealtimeConnectionIdStore @Inject constructor() {
    private data class Entry(
        val owner: Any,
        val binding: HostBinding?,
        val connectionId: String,
        val preferred: Boolean,
    )

    private val lock = Any()
    private val entries = mutableListOf<Entry>()

    fun update(
        owner: Any,
        binding: HostBinding?,
        rawConnectionId: String?,
        preferred: Boolean = false,
    ): Boolean {
        val sanitized = sanitizeConnectionId(rawConnectionId)
        synchronized(lock) {
            entries.removeAll { it.owner === owner }
            if (sanitized != null) {
                entries.add(
                    Entry(
                        owner = owner,
                        binding = binding,
                        connectionId = sanitized,
                        preferred = preferred,
                    ),
                )
            }
        }
        return sanitized != null
    }

    fun clearForOwner(owner: Any) {
        synchronized(lock) {
            entries.removeAll { it.owner === owner }
        }
    }

    fun clearForBinding(binding: HostBinding?) {
        synchronized(lock) {
            if (binding == null) {
                entries.clear()
            } else {
                entries.removeAll { it.binding == null || it.binding === binding }
            }
        }
    }

    fun clearAll() {
        synchronized(lock) {
            entries.clear()
        }
    }

    fun current(binding: HostBinding?): String? = synchronized(lock) {
        val matching = if (binding == null) {
            entries
        } else {
            entries.filter { it.binding == null || it.binding === binding }
        }
        matching.lastOrNull { it.preferred }?.connectionId
            ?: matching.lastOrNull()?.connectionId
    }

    override fun toString(): String =
        "RealtimeConnectionIdStore(activeCount=${synchronized(lock) { entries.size }})"

    companion object {
        const val HEADER_NAME = "X-AF-Connection-Id"

        fun sanitizeConnectionId(raw: String?): String? {
            if (raw == null) return null
            val trimmed = raw.trim()
            if (trimmed.isEmpty()) return null
            if (!trimmed.all { ch -> ch.code in 0x21..0x7E }) return null
            return trimmed
        }
    }
}

@Singleton
class DynamicHostInterceptor @Inject constructor(
    private val registry: ActiveHostRegistry,
    private val connectionIdStore: RealtimeConnectionIdStore,
) : Interceptor {

    constructor(registry: ActiveHostRegistry) : this(registry, RealtimeConnectionIdStore())

    init {
        registry.addInvalidationListener {
            connectionIdStore.clearAll()
        }
    }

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
            connectionIdStore.clearForBinding(endpoint.binding)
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

        val isApiPath = effectiveUrl.encodedPath.startsWith("/api/")
        val activeConnectionId = if (isTargetOrigin && secureTransport && endpoint != null && !endpoint.isRevoked && isApiPath) {
            connectionIdStore.current(endpoint.binding)
        } else {
            null
        }
        if (activeConnectionId != null) {
            requestBuilder.header(RealtimeConnectionIdStore.HEADER_NAME, activeConnectionId)
        } else {
            requestBuilder.removeHeader(RealtimeConnectionIdStore.HEADER_NAME)
        }

        val response = chain.proceed(requestBuilder.build())
        if (isTargetOrigin && endpoint != null) {
            if (response.code == 401) {
                connectionIdStore.clearForBinding(endpoint.binding)
                if (!endpoint.bearerToken.isNullOrBlank()) {
                    registry.notifyUnauthorized(endpoint)
                }
            } else if (response.code == 403 && isAuthOrSessionPath(effectiveUrl.encodedPath)) {
                connectionIdStore.clearForBinding(endpoint.binding)
            }
        }
        return response
    }

    private fun isAuthOrSessionPath(encodedPath: String): Boolean =
        encodedPath.startsWith("/api/auth/") || encodedPath.startsWith("/api/sessions/")

    companion object {
        const val PLACEHOLDER_HOST = "agentflow.local"
        const val PLACEHOLDER_BASE_URL = "https://agentflow.local/"
        const val HOST_BINDING_CHANGED_MESSAGE = "호스트 연결이 바뀌었습니다"
        private const val REVOKED_BODY_JSON = """{"error":{"code":"session_revoked","message":"Session revoked"}}"""
        private val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()
    }
}
