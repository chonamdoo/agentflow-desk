package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.domain.repository.PairingFailedException
import com.agentflow.mobile.domain.repository.PairingFailureReason
import java.io.IOException
import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLPeerUnverifiedException
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

internal object PairingTransportFailures {
    private val json = Json { ignoreUnknownKeys = true }

    fun classify(error: IOException, exchangeRequestStarted: Boolean): PairingFailedException {
        val chain = generateSequence<Throwable>(error) { it.cause }.take(8).toList()
        val detail = error.message ?: error.javaClass.simpleName
        fun failure(reason: PairingFailureReason, sent: Boolean) = PairingFailedException(reason, detail, exchangeRequestSent = sent)
        return when {
            chain.any { it is UnknownHostException } -> failure(PairingFailureReason.HOST_NOT_FOUND, sent = false)
            chain.any { it is SSLHandshakeException || it is SSLPeerUnverifiedException } ->
                failure(PairingFailureReason.TLS_FAILED, sent = false)
            chain.any { it is ConnectException || it is NoRouteToHostException } ->
                failure(PairingFailureReason.NOT_ON_TAILNET, sent = false)
            exchangeRequestStarted -> failure(PairingFailureReason.RESPONSE_LOST, sent = true)
            chain.any { it is SocketTimeoutException } -> failure(PairingFailureReason.TIMED_OUT, sent = false)
            else -> failure(PairingFailureReason.NOT_ON_TAILNET, sent = false)
        }
    }

    fun fromHttpError(status: Int, rawBody: String?): PairingFailedException {
        val error = rawBody?.let { raw ->
            runCatching { json.parseToJsonElement(raw) as? JsonObject }.getOrNull()?.get("error") as? JsonObject
        }
        val code = (error?.get("code") as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }
        val message = serverErrorMessageKo(code, (error?.get("message") as? JsonPrimitive)?.contentOrNull)
        val reason = when {
            code == "invalid_pair_code" -> PairingFailureReason.CODE_REJECTED
            code == null && status == 401 -> PairingFailureReason.CODE_REJECTED
            code == "tailscale_ingress_required" -> PairingFailureReason.NOT_ON_TAILNET
            else -> PairingFailureReason.SERVER_REJECTED
        }
        val detail = listOfNotNull(message, "HTTP $status" + code?.let { " · $it" }.orEmpty()).joinToString(" · ")
        return PairingFailedException(reason, detail, exchangeRequestSent = true)
    }
}
