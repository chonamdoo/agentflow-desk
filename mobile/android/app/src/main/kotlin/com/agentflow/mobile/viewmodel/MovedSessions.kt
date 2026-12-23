package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.HostProfile

internal class MovedSessions {
    private data class Source(val hostId: String?, val baseUrl: String?, val pairedAtEpochMs: Long?, val sessionId: String)

    private val targets = mutableMapOf<Source, String>()
    private val answeredSends = mutableMapOf<Source, Long>()

    fun record(host: HostProfile?, from: String, to: String?, sendId: Long) {
        val source = source(host, from)
        if (sendId < (answeredSends[source] ?: 0L)) return
        answeredSends[source] = sendId
        if (to == null) targets.remove(source) else targets[source] = to
    }

    fun target(host: HostProfile?, from: String): String? = targets[source(host, from)]

    private fun source(host: HostProfile?, sessionId: String) =
        Source(host?.id, host?.baseUrl, host?.pairedAtEpochMs, sessionId)
}
