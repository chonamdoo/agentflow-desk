package com.agentflow.mobile.prefs

import android.content.Context
import com.agentflow.mobile.domain.repository.PushQuietHours
import dagger.hilt.android.qualifiers.ApplicationContext
import java.time.LocalTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class ReadAloudScope(val label: String, val maxChars: Int, val maxSentences: Int) {
    SUMMARY("요약만", 220, 2),
    FULL("전체", Int.MAX_VALUE, Int.MAX_VALUE),
}

enum class DisplayMode(val label: String) { SYSTEM("시스템 설정"), LIGHT("밝게"), DARK("어둡게") }

data class DevicePrefsState(
    val notificationsEnabled: Boolean = true,
    val readAloud: Boolean = false,
    val readAloudScope: ReadAloudScope = ReadAloudScope.SUMMARY,
    val quietHours: Boolean = false,
    val quietStart: LocalTime = LocalTime.of(22, 0),
    val quietEnd: LocalTime = LocalTime.of(7, 0),
    val followUps: Boolean = true,
    val displayMode: DisplayMode = DisplayMode.SYSTEM,
    val appUpdateAlertsEnabled: Boolean = true,
) {
    fun isQuietNow(now: LocalTime): Boolean = quietHours && when {
        quietStart < quietEnd -> now >= quietStart && now < quietEnd
        quietStart > quietEnd -> now >= quietStart || now < quietEnd
        else -> false
    }

    fun toPushQuietHours(zoneId: ZoneId = ZoneId.systemDefault()): PushQuietHours =
        PushQuietHours(
            enabled = quietHours,
            start = quietStart.format(QUIET_TIME_FORMATTER),
            end = quietEnd.format(QUIET_TIME_FORMATTER),
            timezone = zoneId.id,
        )

    private companion object {
        val QUIET_TIME_FORMATTER: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm")
    }
}

/** Device-local preferences only: nothing here decides an outcome on the server. */
@Singleton
class DevicePrefs @Inject constructor(@ApplicationContext context: Context) {
    private val prefs = context.getSharedPreferences("agentflow_device_prefs", Context.MODE_PRIVATE)
    private val mutable = MutableStateFlow(
        DevicePrefsState(
            notificationsEnabled = prefs.getBoolean("notifications", true),
            readAloud = prefs.getBoolean("read_aloud", false),
            readAloudScope = ReadAloudScope.entries.find { it.name == prefs.getString("read_aloud_scope", null) }
                ?: ReadAloudScope.SUMMARY,
            quietHours = prefs.getBoolean("quiet_hours", false),
            quietStart = LocalTime.ofSecondOfDay(prefs.getLong("quiet_start", 22 * 3600L)),
            quietEnd = LocalTime.ofSecondOfDay(prefs.getLong("quiet_end", 7 * 3600L)),
            followUps = prefs.getBoolean("follow_ups", true),
            displayMode = DisplayMode.entries.find { it.name == prefs.getString("display_mode", null) } ?: DisplayMode.SYSTEM,
            appUpdateAlertsEnabled = prefs.getBoolean("app_update_alerts", true),
        ),
    )
    val state: StateFlow<DevicePrefsState> = mutable.asStateFlow()

    fun setNotifications(value: Boolean) = update("notifications", value) { it.copy(notificationsEnabled = value) }
    fun setReadAloud(value: Boolean) = update("read_aloud", value) { it.copy(readAloud = value) }
    fun setQuietHours(value: Boolean) = update("quiet_hours", value) { it.copy(quietHours = value) }
    fun setFollowUps(value: Boolean) = update("follow_ups", value) { it.copy(followUps = value) }
    fun setAppUpdateAlerts(value: Boolean) = update("app_update_alerts", value) { it.copy(appUpdateAlertsEnabled = value) }

    fun setQuietRange(start: LocalTime, end: LocalTime) {
        require(start != end)
        prefs.edit().putLong("quiet_start", start.toSecondOfDay().toLong())
            .putLong("quiet_end", end.toSecondOfDay().toLong()).apply()
        mutable.value = mutable.value.copy(quietStart = start, quietEnd = end)
    }

    fun setReadAloudScope(scope: ReadAloudScope) {
        prefs.edit().putString("read_aloud_scope", scope.name).apply()
        mutable.value = mutable.value.copy(readAloudScope = scope)
    }

    fun setDisplayMode(mode: DisplayMode) {
        prefs.edit().putString("display_mode", mode.name).apply()
        mutable.value = mutable.value.copy(displayMode = mode)
    }

    fun hiddenUpdateVersion(): String? =
        runCatching { prefs.getString("app_update_hidden_version", null) }.getOrNull()?.takeIf { it.isNotBlank() }

    fun setHiddenUpdateVersion(version: String?) {
        prefs.edit().putString("app_update_hidden_version", version).apply()
    }

    fun pinnedSessions(hostId: String): Set<String> = prefs.getStringSet("pinned_sessions:$hostId", emptySet()).orEmpty()

    fun setPinnedSessions(hostId: String, ids: Set<String>) {
        prefs.edit().putStringSet("pinned_sessions:$hostId", ids).apply()
    }

    fun prunePinnedSessions(hostId: String, validSessionIds: Set<String>) {
        val current = pinnedSessions(hostId)
        val kept = current.intersect(validSessionIds)
        if (kept.size != current.size) {
            setPinnedSessions(hostId, kept)
        }
    }

    fun notifiedApprovalIds(): Set<String> = prefs.getStringSet("notified_approvals", emptySet()).orEmpty().toSet()

    fun setNotifiedApprovalIds(ids: Set<String>) {
        prefs.edit().putStringSet("notified_approvals", ids).apply()
    }

    fun lastConversation(hostId: String): Pair<String, String>? {
        val raw = prefs.getString("last_conversation:$hostId", null) ?: return null
        val sep = raw.indexOf('\t')
        if (sep <= 0 || sep >= raw.lastIndex) return null
        return raw.substring(0, sep) to raw.substring(sep + 1)
    }

    fun setLastConversation(hostId: String, projectId: String, sessionId: String) {
        prefs.edit().putString("last_conversation:$hostId", "$projectId\t$sessionId").apply()
    }

    fun hostPressureHide(hostId: String): String? = prefs.getString("host_pressure_hide:$hostId", null)

    fun setHostPressureHide(hostId: String, record: String?) {
        prefs.edit().putString("host_pressure_hide:$hostId", record).apply()
    }

    fun hasEverRegisteredHost(): Boolean = prefs.getBoolean("first_run_ever_registered", false)

    fun setEverRegisteredHost(value: Boolean) {
        prefs.edit().putBoolean("first_run_ever_registered", value).apply()
    }

    fun hasSkippedFirstRunPairing(): Boolean = prefs.getBoolean("first_run_pairing_skipped", false)

    fun setSkippedFirstRunPairing(value: Boolean) {
        prefs.edit().putBoolean("first_run_pairing_skipped", value).apply()
    }

    private fun update(key: String, value: Boolean, transform: (DevicePrefsState) -> DevicePrefsState) {
        prefs.edit().putBoolean(key, value).apply()
        mutable.value = transform(mutable.value)
    }
}
