package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.TailscaleHostValidator
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okio.BufferedSource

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
    private val maxFrameBytes: Int = MAX_SSE_FRAME_BYTES,
) {
    fun streamBot(
        baseUrl: String,
        botId: String,
        bearerToken: String?,
        runId: String? = null,
        once: Boolean = false,
        template: String = TailscaleHostValidator.DEFAULT_AG_UI_TEMPLATE,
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

            val call = sseClient.newCall(requestBuilder.build())
            val outcome = try {
                withContext(Dispatchers.IO) {
                    call.execute().use { response ->
                        if (!response.isSuccessful) {
                            val status = response.code
                            val fatal = status in 400..499 && status != 429
                            return@withContext StreamTermination.Failed("HTTP $status", fatal)
                        }
                        val body = response.body
                            ?: return@withContext StreamTermination.Failed("Empty SSE response body", fatal = false)

                        attempt = 0
                        send(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
                        readSseStream(
                            source = body.source(),
                            onEventPayload = { payload ->
                                runCatching { AgUiEventParser.parse(payload) }
                                    .onSuccess { event ->
                                        send(AgUiStreamSignal.EventReceived(event))
                                    }
                                    .onFailure { error ->
                                        send(
                                            AgUiStreamSignal.StreamError(
                                                message = error.message ?: "AG-UI parse failure",
                                                willRetry = false,
                                            ),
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
                StreamTermination.Failed(ioError.message ?: "SSE stream failed", fatal = false)
            } finally {
                call.cancel()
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
        onEventPayload: suspend (String) -> Unit,
    ): StreamTermination {
        val dataLines = ArrayList<String>()
        var frameDataBytes = 0L
        val limitBytes = maxFrameBytes.toLong()

        suspend fun flushPendingEvent() {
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
                flushPendingEvent()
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
                if (field == "data") {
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
            }

            if (lineRead.eof) {
                flushPendingEvent()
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

    private sealed interface StreamTermination {
        data object Completed : StreamTermination
        data class Failed(val message: String, val fatal: Boolean) : StreamTermination
    }

    companion object {
        const val MAX_SSE_FRAME_BYTES: Int = 4 * 1024 * 1024
    }
}
