package com.agentflow.mobile.personal

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.provider.CalendarContract
import androidx.core.content.ContextCompat
import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.DeviceCalendarOption
import com.agentflow.mobile.core.model.DevicePermissionStatus
import com.agentflow.mobile.core.model.PersonalAccessPolicy
import dagger.hilt.android.qualifiers.ApplicationContext
import java.time.Instant
import java.time.OffsetDateTime
import javax.inject.Inject
import javax.inject.Singleton

sealed interface CalendarBusyReadResult {
    data class Success(val intervals: List<BusyInterval>) : CalendarBusyReadResult
    data class Unavailable(val status: DevicePermissionStatus) : CalendarBusyReadResult
}

interface DeviceCalendarBusyProvider {
    fun hasCalendarPermission(): Boolean
    fun listCalendars(): List<DeviceCalendarOption>
    fun readBusyIntervals(
        calendarIds: Set<Long>,
        windowStartIso: String,
        windowEndIso: String,
        previouslyGranted: Boolean,
    ): CalendarBusyReadResult
}

@Singleton
class AndroidDeviceCalendarBusyProvider @Inject constructor(
    @ApplicationContext private val context: Context,
) : DeviceCalendarBusyProvider {

    override fun hasCalendarPermission(): Boolean =
        ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.READ_CALENDAR,
        ) == PackageManager.PERMISSION_GRANTED

    override fun listCalendars(): List<DeviceCalendarOption> {
        if (!hasCalendarPermission()) return emptyList()
        val projection = arrayOf(
            CalendarContract.Calendars._ID,
            CalendarContract.Calendars.CALENDAR_DISPLAY_NAME,
            CalendarContract.Calendars.ACCOUNT_NAME,
        )
        return try {
            val out = mutableListOf<DeviceCalendarOption>()
            context.contentResolver.query(
                CalendarContract.Calendars.CONTENT_URI,
                projection,
                "${CalendarContract.Calendars.VISIBLE} = 1",
                null,
                null,
            )?.use { cursor ->
                val idIdx = cursor.getColumnIndex(CalendarContract.Calendars._ID)
                val nameIdx = cursor.getColumnIndex(CalendarContract.Calendars.CALENDAR_DISPLAY_NAME)
                val accountIdx = cursor.getColumnIndex(CalendarContract.Calendars.ACCOUNT_NAME)
                while (cursor.moveToNext()) {
                    if (idIdx < 0) continue
                    val id = cursor.getLong(idIdx)
                    val displayName = if (nameIdx >= 0) cursor.getString(nameIdx).orEmpty() else ""
                    val account = if (accountIdx >= 0) cursor.getString(accountIdx).orEmpty() else ""
                    out.add(
                        DeviceCalendarOption(
                            calendarId = id,
                            displayName = displayName.ifBlank { "캘린더 #$id" },
                            accountName = account,
                        ),
                    )
                }
            }
            out
        } catch (_: SecurityException) {
            emptyList()
        }
    }

    override fun readBusyIntervals(
        calendarIds: Set<Long>,
        windowStartIso: String,
        windowEndIso: String,
        previouslyGranted: Boolean,
    ): CalendarBusyReadResult {
        if (!hasCalendarPermission()) {
            val status = if (previouslyGranted) {
                DevicePermissionStatus.GRANTED_THEN_REVOKED
            } else {
                DevicePermissionStatus.DENIED
            }
            return CalendarBusyReadResult.Unavailable(status)
        }
        if (calendarIds.isEmpty()) {
            return CalendarBusyReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        }
        val winStartMs = parseIsoMillis(windowStartIso)
            ?: return CalendarBusyReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        val winEndMs = parseIsoMillis(windowEndIso)
            ?: return CalendarBusyReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        if (winStartMs >= winEndMs) {
            return CalendarBusyReadResult.Unavailable(DevicePermissionStatus.EMPTY_NO_TARGET)
        }
        val builder = CalendarContract.Instances.CONTENT_URI.buildUpon()
        ContentUris.appendId(builder, winStartMs)
        ContentUris.appendId(builder, winEndMs)
        val projection = arrayOf(
            CalendarContract.Instances.BEGIN,
            CalendarContract.Instances.END,
            CalendarContract.Instances.AVAILABILITY,
            CalendarContract.Instances.CALENDAR_ID,
            CalendarContract.Instances.STATUS,
        )
        val selection = "${CalendarContract.Instances.VISIBLE} = 1"
        return try {
            val raw = mutableListOf<Pair<Long, Long>>()
            context.contentResolver.query(
                builder.build(),
                projection,
                selection,
                null,
                "${CalendarContract.Instances.BEGIN} ASC",
            )?.use { cursor ->
                val beginIdx = cursor.getColumnIndex(CalendarContract.Instances.BEGIN)
                val endIdx = cursor.getColumnIndex(CalendarContract.Instances.END)
                val availIdx = cursor.getColumnIndex(CalendarContract.Instances.AVAILABILITY)
                val calIdIdx = cursor.getColumnIndex(CalendarContract.Instances.CALENDAR_ID)
                val statusIdx = cursor.getColumnIndex(CalendarContract.Instances.STATUS)
                while (cursor.moveToNext()) {
                    if (beginIdx < 0 || endIdx < 0 || calIdIdx < 0) continue
                    val calId = cursor.getLong(calIdIdx)
                    if (calId !in calendarIds) continue
                    val eventStatus = if (statusIdx >= 0) {
                        cursor.getInt(statusIdx)
                    } else {
                        CalendarContract.Events.STATUS_CONFIRMED
                    }
                    if (eventStatus == CalendarContract.Events.STATUS_CANCELED) continue
                    val availability = if (availIdx >= 0) {
                        cursor.getInt(availIdx)
                    } else {
                        CalendarContract.Events.AVAILABILITY_BUSY
                    }
                    if (availability == CalendarContract.Events.AVAILABILITY_FREE) continue
                    raw.add(cursor.getLong(beginIdx) to cursor.getLong(endIdx))
                }
            }
            val intervals = PersonalAccessPolicy.filterAndClampBusyIntervals(
                rawIntervals = raw,
                windowStartIso = windowStartIso,
                windowEndIso = windowEndIso,
            )
            CalendarBusyReadResult.Success(intervals)
        } catch (_: SecurityException) {
            val status = if (previouslyGranted) {
                DevicePermissionStatus.GRANTED_THEN_REVOKED
            } else {
                DevicePermissionStatus.RESTRICTED_LIMITED
            }
            CalendarBusyReadResult.Unavailable(status)
        }
    }

    private fun parseIsoMillis(iso: String): Long? =
        runCatching { Instant.parse(iso).toEpochMilli() }.getOrNull()
            ?: runCatching { OffsetDateTime.parse(iso).toInstant().toEpochMilli() }.getOrNull()
}
