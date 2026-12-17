package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import java.time.Instant
import java.time.format.DateTimeParseException
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

internal class SubscriptionReader(
    private val hosts: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val registry: ActiveHostRegistry,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private data class Snapshot(
        val binding: HostBinding,
        val profile: HostProfile,
        val fetchedAt: Long,
        val refreshAt: Long,
        val entries: List<SubscriptionLimit>,
    )

    private val lock = Mutex()
    private var cached: Snapshot? = null

    fun observe(host: HostProfile): Flow<Loadable<List<SubscriptionLimit>?>> = channelFlow {
        snapshots(host).collectLatest { state ->
            val entries = (state as? Loadable.Loaded)?.value
            if (entries == null) {
                send(state)
                return@collectLatest
            }
            while (true) {
                val at = now()
                val rows = entries.map { it.atTime(at) }
                send(Loadable.Loaded(rows))
                val reset = rows.asSequence().filter { it.state == "available" }
                    .mapNotNull { it.resetsAtEpochMs }.minOrNull() ?: return@collectLatest
                delay(reset - at)
            }
        }
    }.distinctUntilChanged()

    private fun snapshots(host: HostProfile): Flow<Loadable<List<SubscriptionLimit>?>> = channelFlow {
        val invalidations = callbackFlow {
            val unsubscribe = registry.addInvalidationListener { trySend(Unit) }
            trySend(Unit)
            awaitClose(unsubscribe)
        }
        invalidations.combine(hosts.activeProfile) { _, _ -> registry.snapshot() }.collectLatest { endpoint ->
            fun current() = endpoint != null && !endpoint.isRevoked && registry.snapshot() === endpoint &&
                endpoint.hostId == host.id && endpoint.baseUrl == host.baseUrl &&
                endpoint.pairedAtEpochMs == host.pairedAtEpochMs && hosts.activeProfile.value == host
            send(Loadable.Loading)
            while (true) {
                if (endpoint == null || !current()) {
                    send(Loadable.Idle)
                    return@collectLatest
                }
                val snapshot = try {
                    lock.withLock {
                        check(current())
                        cached?.takeIf {
                            it.binding === endpoint.binding && it.profile == host && now() in it.fetchedAt until it.refreshAt
                        } ?: read(host, endpoint).also {
                            check(current())
                            cached = it
                        }
                    }
                } catch (error: CancellationException) {
                    throw error
                } catch (_: Exception) {
                    send(if (current()) Loadable.Failed("한도 조회 실패") else Loadable.Idle)
                    return@collectLatest
                }
                if (!current()) {
                    send(Loadable.Idle)
                    return@collectLatest
                }
                if (snapshot == null) {
                    send(Loadable.Loaded(null))
                    return@collectLatest
                }
                val remainingMs = snapshot.refreshAt - now()
                if (remainingMs > 0) {
                    send(Loadable.Loaded(snapshot.entries))
                    delay(remainingMs)
                }
            }
        }
    }

    private fun SubscriptionLimit.atTime(at: Long): SubscriptionLimit =
        if (state == "available" && resetsAtEpochMs?.let { it <= at } == true) {
            copy(state = "expired", remainingPercent = null)
        } else {
            this
        }

    private suspend fun read(host: HostProfile, endpoint: ActiveHostEndpoint): Snapshot? {
        val response = api.getUsageLimits(endpoint.binding)
        check(response.isSuccessful)
        val summary = checkNotNull(response.body()).summary ?: return null
        require(summary.refreshAfterSeconds > 0)
        val fetchedAt = now()
        var refreshAt = fetchedAt + summary.refreshAfterSeconds * 1000L
        val rows = summary.entries.map { entry ->
            val reset = entry.resetsAt.epochMillis()
            val state = when {
                entry.state != "available" -> entry.state
                entry.remainingPercent == null || entry.remainingPercent !in 0..100 -> "unknown"
                entry.resetsAt != null && reset == null -> "unknown"
                reset != null && reset <= fetchedAt -> "expired"
                else -> "available"
            }
            if (state == "available" && reset != null) refreshAt = minOf(refreshAt, reset)
            SubscriptionLimit(
                entry.provider, entry.accountId, entry.displayName.ifBlank { entry.provider },
                entry.accountLabel, entry.source, state, entry.remainingPercent.takeIf { state == "available" },
                entry.observedAt.epochMillis(), reset, entry.windowId,
            )
        }
        return Snapshot(endpoint.binding, host, fetchedAt, refreshAt, rows)
    }

    private fun String?.epochMillis(): Long? = try {
        this?.let { Instant.parse(it).toEpochMilli() }
    } catch (_: DateTimeParseException) {
        null
    }
}
