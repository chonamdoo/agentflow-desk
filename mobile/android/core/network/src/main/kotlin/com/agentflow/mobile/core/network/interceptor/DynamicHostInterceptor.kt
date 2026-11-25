package com.agentflow.mobile.core.network.interceptor

import java.util.concurrent.atomic.AtomicReference
import javax.inject.Inject
import javax.inject.Singleton
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.Response

data class ActiveHostEndpoint(
    val baseUrl: String,
    val bearerToken: String?,
)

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
        val endpoint = registry.snapshot() ?: return chain.proceed(original)

        val requestBuilder = original.newBuilder()
        if (original.url.host == PLACEHOLDER_HOST) {
            val targetBase = endpoint.baseUrl.toHttpUrlOrNull()
            if (targetBase != null) {
                val rewrittenUrl = original.url.newBuilder()
                    .scheme(targetBase.scheme)
                    .host(targetBase.host)
                    .port(targetBase.port)
                    .build()
                requestBuilder.url(rewrittenUrl)
            }
        }

        if (original.header("Authorization").isNullOrBlank() && !endpoint.bearerToken.isNullOrBlank()) {
            requestBuilder.header("Authorization", "Bearer ${endpoint.bearerToken}")
        }

        return chain.proceed(requestBuilder.build())
    }

    companion object {
        const val PLACEHOLDER_HOST = "agentflow.local"
        const val PLACEHOLDER_BASE_URL = "https://agentflow.local/"
    }
}
