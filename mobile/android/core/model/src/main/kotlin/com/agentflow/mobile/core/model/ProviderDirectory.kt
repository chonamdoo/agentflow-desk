package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

@Immutable
data class ProviderEntry(
    val id: ProviderId,
    val displayName: String,
    val aliases: ImmutableList<String> = persistentListOf(),
    val usesLogin: Boolean = true,
    val accountCapabilities: ProviderAccountCapabilities = ProviderAccountCapabilities.DEFAULT_DISABLED,
    val supportsReadOnly: Boolean = false,
    val supportsCompact: Boolean? = null,
    val liveTodoStream: Boolean? = null,
    val liveSubagentStream: Boolean? = null,
    val discovery: ProviderDiscoveryInfo? = null,
)

@Immutable
data class ProviderDirectory(
    val entries: ImmutableList<ProviderEntry> = persistentListOf(),
) {
    fun entry(raw: String?): ProviderEntry? {
        val key = raw?.trim().orEmpty()
        if (key.isEmpty()) return null
        return entries.firstOrNull { it.id.wire.equals(key, ignoreCase = true) }
            ?: entries.firstOrNull { entry -> entry.aliases.any { it.equals(key, ignoreCase = true) } }
    }

    fun idOf(raw: String?): ProviderId? =
        entry(raw)?.id ?: raw?.trim()?.takeIf { it.isNotEmpty() }?.let { ProviderId(it.lowercase()) }

    fun keyOf(raw: String?): String = idOf(raw)?.wire?.lowercase().orEmpty()

    fun nameOf(raw: String?): String =
        entry(raw)?.displayName ?: raw?.trim()?.takeIf { it.isNotEmpty() } ?: UNDECIDED

    fun nameOf(id: ProviderId): String = nameOf(id.wire)

    fun orderOf(raw: String): Int =
        entry(raw)?.let(entries::indexOf) ?: Int.MAX_VALUE

    companion object {
        const val UNDECIDED = "정해지지 않음"
    }
}
