package com.agentflow.mobile.prefs

import android.content.Context
import dagger.hilt.android.qualifiers.ApplicationContext
import java.time.LocalTime
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

data class DevicePrefsState(
    val notificationsEnabled: Boolean = true,
    val readAloud: Boolean = false,
    val quietHours: Boolean = false,
)

/** Device-local preferences only: nothing here decides an outcome on the server. */
@Singleton
class DevicePrefs @Inject constructor(@ApplicationContext context: Context) {
    private val prefs = context.getSharedPreferences("agentflow_device_prefs", Context.MODE_PRIVATE)
    private val mutable = MutableStateFlow(
        DevicePrefsState(
            notificationsEnabled = prefs.getBoolean("notifications", true),
            readAloud = prefs.getBoolean("read_aloud", false),
            quietHours = prefs.getBoolean("quiet_hours", false),
        ),
    )
    val state: StateFlow<DevicePrefsState> = mutable.asStateFlow()

    fun setNotifications(value: Boolean) = update("notifications", value) { it.copy(notificationsEnabled = value) }
    fun setReadAloud(value: Boolean) = update("read_aloud", value) { it.copy(readAloud = value) }
    fun setQuietHours(value: Boolean) = update("quiet_hours", value) { it.copy(quietHours = value) }

    fun notifiedApprovalIds(): Set<String> = prefs.getStringSet("notified_approvals", emptySet()).orEmpty().toSet()

    fun setNotifiedApprovalIds(ids: Set<String>) {
        prefs.edit().putStringSet("notified_approvals", ids).apply()
    }

    private fun update(key: String, value: Boolean, transform: (DevicePrefsState) -> DevicePrefsState) {
        prefs.edit().putBoolean(key, value).apply()
        mutable.value = transform(mutable.value)
    }

    companion object {
        const val QUIET_RANGE_LABEL = "22:00 ~ 07:00"

        fun isQuietNow(now: LocalTime): Boolean = now >= LocalTime.of(22, 0) || now < LocalTime.of(7, 0)
    }
}
