package com.agentflow.mobile.core.network.interceptor

import com.agentflow.mobile.core.model.TailscaleHostValidator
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

    fun update(baseUrl: String?, bearerToken: String?) {
        if (baseUrl.isNullOrBlank()) {
            current.set(null)
            return
        }
        current.set(ActiveHostEndpoint(baseUrl = baseUrl, bearerToken = bearerToken))
    }

    fun snapshot(): ActiveHostEndpoint? = current.get()
}

@Singleton
class DynamicHostInterceptor @Inject constructor(
    private val registry: ActiveHostRegistry,
) : Interceptor {

    override fun intercept(chain: Interceptor.Chain): Response {
        val original = chain.request()
        val endpoint = registry.snapshot()
        val expected = original.tag(HostBinding::class.java)
        if (expected != null && expected !== endpoint?.binding) throw java.io.IOException("호스트 연결이 바뀌었습니다")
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

        return chain.proceed(requestBuilder.build())
    }

    companion object {
        const val PLACEHOLDER_HOST = "agentflow.local"
        const val PLACEHOLDER_BASE_URL = "https://agentflow.local/"
    }
}
