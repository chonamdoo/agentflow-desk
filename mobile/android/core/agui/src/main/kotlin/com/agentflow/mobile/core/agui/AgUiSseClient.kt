package com.agentflow.mobile.core.agui

import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.isActive
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.sse.EventSource
import okhttp3.sse.EventSourceListener
import okhttp3.sse.EventSources

sealed interface AgUiStreamSignal {
    data class ConnectionChanged(val status: AgUiConnectionStatus) : AgUiStreamSignal
    data class EventReceived(val event: AgUiEvent) : AgUiStreamSignal
    data class StreamError(val message: String, val willRetry: Boolean) : AgUiStreamSignal
}

data class AgUiReconnectPolicy(
    val initialDelayMs: Long = 500L,
    val maxDelayMs: Long = 15_000L,
    val maxRetries: Int = 8,
) {
    fun delayForAttempt(attempt: Int): Long {
        if (attempt <= 0) return initialDelayMs
        val shift = attempt.coerceAtMost(10)
        val computed = initialDelayMs shl shift
        return computed.coerceAtMost(maxDelayMs)
    }
}

class AgUiSseClient(
    private val httpClient: OkHttpClient,
    private val reconnectPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy(),
) {
    fun streamBot(
        baseUrl: String,
        botId: String,
        bearerToken: String?,
        runId: String? = null,
        once: Boolean = false,
        template: String = "/api/ag-ui/bots/{botId}/stream",
    ): Flow<AgUiStreamSignal> = channelFlow {
        val sseClient = httpClient.newBuilder()
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()
        val factory = EventSources.createFactory(sseClient)
        val streamUrl = buildStreamUrl(baseUrl, botId, runId, once, template)

        var attempt = 0
        while (currentCoroutineContext().isActive) {
            send(
                AgUiStreamSignal.ConnectionChanged(
                    if (attempt == 0) AgUiConnectionStatus.CONNECTING else AgUiConnectionStatus.RECONNECTING,
                ),
            )

            val requestBuilder = Request.Builder()
                .url(streamUrl)
                .header("Accept", "text/event-stream")
                .header("Cache-Control", "no-cache")
            if (!bearerToken.isNullOrBlank()) {
                requestBuilder.header("Authorization", "Bearer $bearerToken")
            }

            val closedSignal = CompletableDeferred<StreamTermination>()
            val listener = object : EventSourceListener() {
                override fun onOpen(eventSource: EventSource, response: Response) {
                    attempt = 0
                    trySend(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
                }

                override fun onEvent(
                    eventSource: EventSource,
                    id: String?,
                    type: String?,
                    data: String,
                ) {
                    if (data.isBlank()) return
                    runCatching { AgUiEventParser.parse(data) }
                        .onSuccess { event ->
                            trySend(AgUiStreamSignal.EventReceived(event))
                        }
                        .onFailure { error ->
                            trySend(
                                AgUiStreamSignal.StreamError(
                                    message = error.message ?: "AG-UI parse failure",
                                    willRetry = false,
                                ),
                            )
                        }
                }

                override fun onClosed(eventSource: EventSource) {
                    closedSignal.complete(StreamTermination.Completed)
                }

                override fun onFailure(
                    eventSource: EventSource,
                    t: Throwable?,
                    response: Response?,
                ) {
                    val status = response?.code
                    val detail = t?.message ?: status?.let { "HTTP $it" } ?: "SSE stream failed"
                    val fatal = status != null && status in 400..499 && status != 429
                    closedSignal.complete(StreamTermination.Failed(detail, fatal))
                }
            }

            val source = factory.newEventSource(requestBuilder.build(), listener)
            val outcome = try {
                closedSignal.await()
            } catch (cancel: CancellationException) {
                source.cancel()
                throw cancel
            } finally {
                source.cancel()
            }

            when (outcome) {
                StreamTermination.Completed -> {
                    if (once) {
                        send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.IDLE))
                        break
                    }
                }

                is StreamTermination.Failed -> {
                    val canRetry = !once && !outcome.fatal && attempt < reconnectPolicy.maxRetries
                    send(AgUiStreamSignal.StreamError(outcome.message, willRetry = canRetry))
                    if (!canRetry) {
                        send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                        break
                    }
                }
            }

            val backoffMs = reconnectPolicy.delayForAttempt(attempt)
            attempt += 1
            delay(backoffMs)
        }
    }

    internal fun buildStreamUrl(
        baseUrl: String,
        botId: String,
        runId: String?,
        once: Boolean,
        template: String,
    ): String {
        val cleanBase = baseUrl.trimEnd('/')
        val resolvedPath = template.replace("{botId}", botId).let { path ->
            if (path.startsWith("/")) path else "/$path"
        }
        val queryParts = buildList {
            if (!runId.isNullOrBlank()) add("runId=$runId")
            if (once) add("once=1")
        }
        return if (queryParts.isEmpty()) {
            "$cleanBase$resolvedPath"
        } else {
            "$cleanBase$resolvedPath?${queryParts.joinToString("&")}"
        }
    }

    private sealed interface StreamTermination {
        data object Completed : StreamTermination
        data class Failed(val message: String, val fatal: Boolean) : StreamTermination
    }
}
