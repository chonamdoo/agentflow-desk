package com.agentflow.mobile.ui.components

enum class HostPressureHideMode(val label: String) {
    UNTIL_CALM("풀릴 때까지"),
    ONE_HOUR("1시간"),
}

data class HostPressureHide(
    val kind: HostPressureKind,
    val untilEpochMs: Long? = null,
    val calmSinceEpochMs: Long? = null,
) {
    fun encode(): String = "${kind.wire}|${untilEpochMs ?: ""}|${calmSinceEpochMs ?: ""}"

    companion object {
        fun decode(raw: String?): HostPressureHide? {
            val parts = raw?.split('|')?.takeIf { it.size == 3 } ?: return null
            val kind = HostPressureKind.fromWire(parts[0])?.takeIf(HostPressureHidePolicy::canHide) ?: return null
            return HostPressureHide(kind, parts[1].toLongOrNull(), parts[2].toLongOrNull())
        }
    }
}

object HostPressureHidePolicy {
    const val ONE_HOUR_MS: Long = 60 * 60_000L
    const val CALM_RELEASE_MS: Long = 2 * 60_000L

    fun canHide(kind: HostPressureKind?): Boolean =
        kind == HostPressureKind.CPU || kind == HostPressureKind.MEMORY

    fun start(kind: HostPressureKind, mode: HostPressureHideMode, nowMs: Long): HostPressureHide? {
        if (!canHide(kind)) return null
        return when (mode) {
            HostPressureHideMode.UNTIL_CALM -> HostPressureHide(kind)
            HostPressureHideMode.ONE_HOUR -> HostPressureHide(kind, untilEpochMs = nowMs + ONE_HOUR_MS)
        }
    }

    fun advance(hide: HostPressureHide, current: HostPressureKind?, nowMs: Long): HostPressureHide? {
        val overload = current?.takeIf(::canHide)
        if (overload != null && overload != hide.kind) return null
        if (hide.untilEpochMs != null) {
            return hide.takeIf { hide.untilEpochMs - nowMs in 1L..ONE_HOUR_MS }
        }
        val calmSince = hide.calmSinceEpochMs?.takeIf { it <= nowMs }
        if (calmSince != null && nowMs - calmSince >= CALM_RELEASE_MS) return null
        return hide.copy(calmSinceEpochMs = if (overload == null) calmSince ?: nowMs else null)
    }
}
