package com.agentflow.mobile.core.agui

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import com.agentflow.mobile.core.model.TailscaleHostValidator
import java.io.IOException
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.concurrent.TimeUnit
import kotlin.random.Random
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okio.BufferedSource

@Stable
sealed interface AgUiStreamSignal {
    @Immutable
    data class ConnectionChanged(val status: AgUiConnectionStatus) : AgUiStreamSignal
    @Immutable
    data class EventReceived(val event: AgUiEvent) : AgUiStreamSignal
    @Immutable
    data class StreamError(val message: String, val willRetry: Boolean) : AgUiStreamSignal
    @Immutable
    data object GenUiAmbiguous : AgUiStreamSignal
}

@Immutable
data class AgUiReconnectPolicy(
    val initialDelayMs: Long = 500L,
    val maxDelayMs: Long = 15_000L,
    val maxRetries: Int = 8,
    val quickEofThresholdMs: Long = 5_000L,
    val jitterFraction: Double = DEFAULT_JITTER_FRACTION,
) {
    fun delayForAttempt(attempt: Int, randomUnit: Double = 0.5): Long {
        if (attempt <= 0) {
            return applyBackoffJitter(initialDelayMs, maxDelayMs, randomUnit, jitterFraction)
        }
        val shift = attempt.coerceAtMost(10)
        val computed = (initialDelayMs shl shift).coerceAtMost(maxDelayMs)
        return applyBackoffJitter(computed, maxDelayMs, randomUnit, jitterFraction)
    }

    companion object {
        const val DEFAULT_JITTER_FRACTION: Double = 0.2

        fun applyBackoffJitter(
            baseDelayMs: Long,
            maxDelayMs: Long,
            randomUnit: Double,
            jitterFraction: Double = DEFAULT_JITTER_FRACTION,
        ): Long {
            val cappedBase = baseDelayMs.coerceIn(0L, maxDelayMs.coerceAtLeast(0L))
            if (cappedBase == 0L) return 0L
            val safeUnit = randomUnit.coerceIn(0.0, 1.0)
            val safeFraction = jitterFraction.coerceIn(0.0, 0.5)
            val multiplier = 1.0 + (safeUnit * 2.0 - 1.0) * safeFraction
            return (cappedBase * multiplier).toLong().coerceIn(1L, maxDelayMs.coerceAtLeast(1L))
        }
    }
}

class AgUiSseClient(
    private val httpClient: OkHttpClient,
    private val reconnectPolicy: AgUiReconnectPolicy = AgUiReconnectPolicy(),
    private val maxFrameBytes: Int = MAX_SSE_FRAME_BYTES,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
    private val delayFn: suspend (Long) -> Unit = { delay(it) },
    private val jitterRandom: () -> Double = { Random.nextDouble() },
) {
    fun streamBot(
        baseUrl: String,
        botId: String,
        bearerToken: String?,
        runId: String? = null,
        once: Boolean = false,
        template: String = TailscaleHostValidator.DEFAULT_AG_UI_TEMPLATE,
        configureRequest: (Request.Builder) -> Unit = {},
        onUnauthorized: () -> Unit = {},
    ): Flow<AgUiStreamSignal> = channelFlow {
        val streamUrl = runCatching {
            buildStreamUrl(baseUrl, botId, runId, once, template)
        }.getOrElse { error ->
            send(
                AgUiStreamSignal.StreamError(
                    message = error.message ?: "Invalid AG-UI stream URL",
                    willRetry = false,
                ),
            )
            send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
            return@channelFlow
        }

        if (!bearerToken.isNullOrBlank() && !TailscaleHostValidator.isSecureForBearer(streamUrl)) {
            send(
                AgUiStreamSignal.StreamError(
                    message = "Refusing to send Bearer token over cleartext HTTP to remote host",
                    willRetry = false,
                ),
            )
            send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
            return@channelFlow
        }

        val sseClient = httpClient.newBuilder()
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()

        var attempt = 0
        var consecutiveQuickEofs = 0
        var retryAfterAttempts = 0
        val maxRetryAfterAttempts = reconnectPolicy.maxRetries * 4
        var everConnected = false
        var lastEventId: String? = null
        while (currentCoroutineContext().isActive) {
            send(
                AgUiStreamSignal.ConnectionChanged(
                    if (!everConnected && attempt == 0) AgUiConnectionStatus.CONNECTING else AgUiConnectionStatus.RECONNECTING,
                ),
            )

            val requestBuilder = Request.Builder()
                .url(streamUrl)
                .header("Accept", "text/event-stream")
                .header("Cache-Control", "no-cache")
            if (!bearerToken.isNullOrBlank()) {
                requestBuilder.header("Authorization", "Bearer $bearerToken")
            }
            val currentLastEventId = lastEventId
            if (!currentLastEventId.isNullOrEmpty()) {
                requestBuilder.header("Last-Event-ID", currentLastEventId)
            }
            configureRequest(requestBuilder)

            val call = sseClient.newCall(requestBuilder.build())
            val cancelWatcher = launch(Dispatchers.IO, start = CoroutineStart.UNDISPATCHED) {
                try {
                    awaitCancellation()
                } finally {
                    call.cancel()
                }
            }
            var streamStartedAtMs = 0L
            var receivedEventCount = 0
            val outcome = try {
                withContext(Dispatchers.IO) {
                    call.execute().use { response ->
                        if (!response.isSuccessful) {
                            val status = response.code
                            if (status == 401) {
                                onUnauthorized()
                            }
                            val fatal = status in 400..499 && status != 429
                            val retryAfterMs = if (status == 429 || status == 503) {
                                parseRetryAfterMs(response.header("Retry-After"), clockMs())
                            } else {
                                null
                            }
                            return@withContext StreamTermination.Failed(
                                message = "HTTP $status",
                                fatal = fatal,
                                retryAfterMs = retryAfterMs,
                            )
                        }
                        val body = response.body
                            ?: return@withContext StreamTermination.Failed("Empty SSE response body", fatal = false)

                        everConnected = true
                        streamStartedAtMs = clockMs()
                        send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
                        readSseStream(
                            source = body.source(),
                            onEventId = { eventId -> lastEventId = eventId },
                            onEventPayload = { payload ->
                                runCatching { AgUiEventParser.parse(payload, streamBotId = botId) }
                                    .onSuccess { event ->
                                        receivedEventCount += 1
                                        send(AgUiStreamSignal.EventReceived(event))
                                    }
                                    .onFailure { error ->
                                        send(
                                            if (error is AgUiAmbiguousGenUiException) {
                                                AgUiStreamSignal.GenUiAmbiguous
                                            } else {
                                                AgUiStreamSignal.StreamError(
                                                    message = error.message ?: "AG-UI parse failure",
                                                    willRetry = false,
                                                )
                                            },
                                        )
                                    }
                            },
                        )
                    }
                }
            } catch (cancel: CancellationException) {
                call.cancel()
                throw cancel
            } catch (ioError: IOException) {
                if (!currentCoroutineContext().isActive) {
                    throw CancellationException("SSE stream cancelled", ioError)
                }
                val isBindingChanged = ioError.message == HOST_BINDING_CHANGED_MESSAGE
                StreamTermination.Failed(ioError.message ?: "SSE stream failed", fatal = isBindingChanged)
            } finally {
                cancelWatcher.cancel()
                call.cancel()
            }

            val streamDurationMs = if (streamStartedAtMs > 0L) (clockMs() - streamStartedAtMs).coerceAtLeast(0L) else 0L
            val wasHealthyStream = streamStartedAtMs > 0L &&
                streamDurationMs >= reconnectPolicy.quickEofThresholdMs &&
                receivedEventCount > 0
            if (wasHealthyStream) {
                attempt = 0
                consecutiveQuickEofs = 0
                retryAfterAttempts = 0
            }

            val backoffMs: Long = when (outcome) {
                StreamTermination.Completed -> {
                    if (once) {
                        send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.IDLE))
                        break
                    }
                    if (!wasHealthyStream) {
                        val canRetry = consecutiveQuickEofs < reconnectPolicy.maxRetries
                        if (!canRetry) {
                            send(
                                AgUiStreamSignal.StreamError(
                                    message = "SSE stream closed repeatedly before stabilizing",
                                    willRetry = false,
                                ),
                            )
                            send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                            break
                        }
                        val delayMs = reconnectPolicy.delayForAttempt(consecutiveQuickEofs, jitterRandom())
                        consecutiveQuickEofs += 1
                        attempt = maxOf(attempt + 1, consecutiveQuickEofs)
                        delayMs
                    } else {
                        reconnectPolicy.delayForAttempt(0, jitterRandom())
                    }
                }

                is StreamTermination.Failed -> {
                    val hasRetryAfter = outcome.retryAfterMs != null
                    val canRetry = !once && !outcome.fatal && if (hasRetryAfter) {
                        retryAfterAttempts < maxRetryAfterAttempts
                    } else {
                        attempt < reconnectPolicy.maxRetries
                    }
                    send(AgUiStreamSignal.StreamError(outcome.message, willRetry = canRetry))
                    if (!canRetry) {
                        send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED))
                        break
                    }
                    if (hasRetryAfter) {
                        val retryAfterBackoff = reconnectPolicy.delayForAttempt(retryAfterAttempts, jitterRandom())
                        retryAfterAttempts += 1
                        maxOf(outcome.retryAfterMs!!, retryAfterBackoff).coerceAtMost(MAX_RETRY_AFTER_MS)
                    } else {
                        val computedBackoff = reconnectPolicy.delayForAttempt(attempt, jitterRandom())
                        attempt += 1
                        computedBackoff
                    }
                }
            }

            delayFn(backoffMs)
        }
    }

    internal fun buildStreamUrl(
        baseUrl: String,
        botId: String,
        runId: String?,
        once: Boolean,
        template: String,
    ): String {
        val trimmedTemplate = template.trim()
        require(TailscaleHostValidator.isValidAgUiTemplate(trimmedTemplate)) {
            "Invalid AG-UI stream template: $template"
        }
        val parsedBase = baseUrl.trim().toHttpUrlOrNull()
            ?: throw IllegalArgumentException("Invalid AG-UI base URL: $baseUrl")

        val builder = parsedBase.newBuilder()
        for (segment in trimmedTemplate.trimStart('/').split('/')) {
            if (segment.isEmpty()) continue
            val resolved = if (segment.contains("{botId}")) {
                segment.replace("{botId}", botId)
            } else {
                segment
            }
            builder.addPathSegment(resolved)
        }
        if (!runId.isNullOrBlank()) {
            builder.addQueryParameter("runId", runId)
        }
        if (once) {
            builder.addQueryParameter("once", "1")
        }
        return builder.build().toString()
    }

    private suspend fun readSseStream(
        source: BufferedSource,
        onEventId: (String) -> Unit,
        onEventPayload: suspend (String) -> Unit,
    ): StreamTermination {
        val dataLines = ArrayList<String>()
        var frameDataBytes = 0L
        var pendingEventId: String? = null
        val limitBytes = maxFrameBytes.toLong()

        suspend fun flushPendingEvent() {
            val committedId = pendingEventId
            pendingEventId = null
            if (committedId != null) {
                onEventId(committedId)
            }
            if (dataLines.isEmpty()) return
            val payload = dataLines.joinToString("\n")
            dataLines.clear()
            frameDataBytes = 0L
            if (payload.isNotBlank()) {
                onEventPayload(payload)
            }
        }

        while (currentCoroutineContext().isActive) {
            val lineRead = readBoundedLine(source, limitBytes + 64L) ?: return StreamTermination.Failed(
                message = "SSE frame exceeded $maxFrameBytes byte limit",
                fatal = true,
            )
            if (lineRead.eof && lineRead.line.isEmpty()) {
                return StreamTermination.Completed
            }

            val line = lineRead.line
            if (line.isEmpty()) {
                flushPendingEvent()
            } else if (!line.startsWith(":")) {
                val colonIndex = line.indexOf(':')
                val field = if (colonIndex >= 0) line.substring(0, colonIndex) else line
                val rawValue = if (colonIndex >= 0) line.substring(colonIndex + 1) else ""
                val value = if (rawValue.startsWith(" ")) rawValue.substring(1) else rawValue
                when (field) {
                    "data" -> {
                        val addedBytes = value.toByteArray(Charsets.UTF_8).size.toLong() +
                            if (dataLines.isEmpty()) 0L else 1L
                        frameDataBytes += addedBytes
                        if (frameDataBytes > limitBytes) {
                            return StreamTermination.Failed(
                                message = "SSE frame exceeded $maxFrameBytes byte limit",
                                fatal = true,
                            )
                        }
                        dataLines.add(value)
                    }
                    "id" -> {
                        if (!value.contains('\u0000')) {
                            pendingEventId = value
                        }
                    }
                }
            }

            if (lineRead.eof) {
                return StreamTermination.Completed
            }
        }
        return StreamTermination.Completed
    }

    private fun readBoundedLine(source: BufferedSource, maxLineBytes: Long): BoundedLine? {
        val maxRead = maxLineBytes + 2L
        val newlineIndex = source.indexOf('\n'.code.toByte(), 0L, maxRead)
        if (newlineIndex >= 0L) {
            if (newlineIndex > maxLineBytes + 1L) return null
            val rawBytes = source.readByteArray(newlineIndex)
            source.skip(1L)
            val effectiveLength = if (rawBytes.isNotEmpty() && rawBytes.last() == '\r'.code.toByte()) {
                rawBytes.size - 1
            } else {
                rawBytes.size
            }
            if (effectiveLength.toLong() > maxLineBytes) return null
            return BoundedLine(String(rawBytes, 0, effectiveLength, Charsets.UTF_8), eof = false)
        }

        if (source.request(maxRead)) {
            return null
        }

        val remaining = source.buffer.size
        if (remaining > maxLineBytes) return null
        if (remaining == 0L) {
            return BoundedLine("", eof = true)
        }
        val rawBytes = source.readByteArray(remaining)
        val effectiveLength = if (rawBytes.isNotEmpty() && rawBytes.last() == '\r'.code.toByte()) {
            rawBytes.size - 1
        } else {
            rawBytes.size
        }
        return BoundedLine(String(rawBytes, 0, effectiveLength, Charsets.UTF_8), eof = true)
    }

    private data class BoundedLine(
        val line: String,
        val eof: Boolean,
    )

    internal fun parseRetryAfterMs(headerValue: String?, nowMs: Long): Long? {
        val trimmed = headerValue?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        trimmed.toLongOrNull()?.let { seconds ->
            if (seconds <= 0L) return 0L
            val cappedSeconds = seconds.coerceAtMost(MAX_RETRY_AFTER_MS / 1_000L)
            return (cappedSeconds * 1_000L).coerceAtMost(MAX_RETRY_AFTER_MS)
        }
        val parsedInstant = runCatching {
            ZonedDateTime.parse(trimmed, DateTimeFormatter.RFC_1123_DATE_TIME).toInstant().toEpochMilli()
        }.getOrNull() ?: return null
        return (parsedInstant - nowMs).coerceIn(0L, MAX_RETRY_AFTER_MS)
    }

    private sealed interface StreamTermination {
        data object Completed : StreamTermination
        data class Failed(
            val message: String,
            val fatal: Boolean,
            val retryAfterMs: Long? = null,
        ) : StreamTermination
    }

    companion object {
        const val MAX_SSE_FRAME_BYTES: Int = 4 * 1024 * 1024
        const val MAX_RETRY_AFTER_MS: Long = 120_000L
        private const val HOST_BINDING_CHANGED_MESSAGE = "호스트 연결이 바뀌었습니다"
    }
}
