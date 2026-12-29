package com.agentflow.mobile.ui.screens

import java.time.DayOfWeek
import java.time.Instant
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale

internal data class ParsedCronSchedule(
    val minutes: BooleanArray,
    val hours: BooleanArray,
    val daysOfMonth: BooleanArray,
    val months: BooleanArray,
    val daysOfWeek: BooleanArray,
    val domRestricted: Boolean,
    val dowRestricted: Boolean,
) {
    fun matchesDay(dayOfMonth: Int, weekdaySun0: Int): Boolean {
        val domOk = dayOfMonth in daysOfMonth.indices && daysOfMonth[dayOfMonth]
        val dowOk = weekdaySun0 in daysOfWeek.indices && daysOfWeek[weekdaySun0]
        return when {
            domRestricted && dowRestricted -> domOk || dowOk
            domRestricted -> domOk
            dowRestricted -> dowOk
            else -> true
        }
    }
}

internal object SchedulePreview {
    private val timeRegex = Regex("""^([01]?\d|2[0-3]):([0-5]\d)$""")
    private val nextRunFormatter = DateTimeFormatter.ofPattern("M월 d일 HH:mm", Locale.KOREAN)
    private val dayAliases = mapOf(
        "sun" to 0,
        "mon" to 1,
        "tue" to 2,
        "wed" to 3,
        "thu" to 4,
        "fri" to 5,
        "sat" to 6,
    )

    val commonTimezones: List<String> = listOf(
        "Asia/Seoul",
        "UTC",
        "Asia/Tokyo",
        "America/Los_Angeles",
        "America/New_York",
        "Europe/London",
    )

    fun availableTimezones(initialTimezone: String?, defaultTimezone: String?): List<String> =
        buildList {
            initialTimezone?.trim()?.takeIf { it.isNotEmpty() && isValidTimezone(it) }?.let(::add)
            defaultTimezone?.trim()?.takeIf { it.isNotEmpty() && isValidTimezone(it) }?.let(::add)
            runCatching { ZoneId.systemDefault().id }.getOrNull()?.takeIf(::isValidTimezone)?.let(::add)
            addAll(commonTimezones)
        }.distinct()

    fun isValidTimezone(timezone: String): Boolean {
        val trimmed = timezone.trim()
        if (trimmed.isEmpty()) return false
        return runCatching { ZoneId.of(trimmed) }.isSuccess
    }

    fun isValidTimeOfDay(raw: String): Boolean = timeRegex.matches(raw.trim())

    fun parseDayOfMonth(raw: String): Int? = raw.trim().toIntOrNull()?.takeIf { it in 1..31 }

    fun buildCronFromPreset(
        mode: String,
        timeOfDay: String,
        daysOfWeek: List<Int>?,
        dayOfMonth: Int?,
    ): String? {
        val match = timeRegex.matchEntire(timeOfDay.trim()) ?: return null
        val hour = match.groupValues[1].toIntOrNull() ?: return null
        val minute = match.groupValues[2].toIntOrNull() ?: return null
        return when (mode) {
            "weekdays" -> "$minute $hour * * 1-5"
            "weekly" -> {
                val csv = daysOfWeek
                    ?.filter { it in 0..6 }
                    ?.distinct()
                    ?.sorted()
                    ?.takeIf { it.isNotEmpty() }
                    ?.joinToString(",")
                    ?: return null
                "$minute $hour * * $csv"
            }
            "monthly" -> {
                val dom = dayOfMonth?.takeIf { it in 1..31 } ?: return null
                "$minute $hour $dom * *"
            }
            "daily" -> "$minute $hour * * *"
            else -> null
        }
    }

    fun parseCron(expression: String): ParsedCronSchedule? {
        val fields = expression.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
        if (fields.size != 5) return null
        val minutes = parseField(fields[0], 0, 59, isDow = false) ?: return null
        val hours = parseField(fields[1], 0, 23, isDow = false) ?: return null
        val daysOfMonth = parseField(fields[2], 1, 31, isDow = false) ?: return null
        val months = parseField(fields[3], 1, 12, isDow = false) ?: return null
        val daysOfWeek = parseField(fields[4], 0, 6, isDow = true) ?: return null
        return ParsedCronSchedule(
            minutes = minutes,
            hours = hours,
            daysOfMonth = daysOfMonth,
            months = months,
            daysOfWeek = daysOfWeek,
            domRestricted = fields[2] != "*",
            dowRestricted = fields[4] != "*",
        )
    }

    fun nextOccurrences(
        expression: String,
        timezone: String,
        count: Int = 3,
        afterMs: Long,
    ): List<Long> {
        if (count <= 0) return emptyList()
        val parsed = parseCron(expression) ?: return emptyList()
        val zone = runCatching { ZoneId.of(timezone.trim()) }.getOrNull() ?: return emptyList()
        val results = ArrayList<Long>(count)
        var cursor = Instant.ofEpochMilli(afterMs)
            .atZone(zone)
            .withSecond(0)
            .withNano(0)
            .plusMinutes(1)
        val limitYear = cursor.year + 3
        while (results.size < count && cursor.year <= limitYear) {
            if (!parsed.months[cursor.monthValue]) {
                cursor = cursor.plusMonths(1).withDayOfMonth(1).withHour(0).withMinute(0)
                continue
            }
            val dowSun0 = when (cursor.dayOfWeek) {
                DayOfWeek.SUNDAY -> 0
                DayOfWeek.MONDAY -> 1
                DayOfWeek.TUESDAY -> 2
                DayOfWeek.WEDNESDAY -> 3
                DayOfWeek.THURSDAY -> 4
                DayOfWeek.FRIDAY -> 5
                DayOfWeek.SATURDAY -> 6
            }
            if (!parsed.matchesDay(cursor.dayOfMonth, dowSun0)) {
                cursor = cursor.plusDays(1).withHour(0).withMinute(0)
                continue
            }
            if (!parsed.hours[cursor.hour]) {
                cursor = cursor.plusHours(1).withMinute(0)
                continue
            }
            if (!parsed.minutes[cursor.minute]) {
                cursor = nextMinuteInHour(cursor, parsed.minutes)
                continue
            }
            results.add(cursor.toInstant().toEpochMilli())
            cursor = cursor.plusMinutes(1)
        }
        return results
    }

    fun formatNextRuns(occurrences: List<Long>, timezone: String): String {
        val zone = runCatching { ZoneId.of(timezone.trim()) }.getOrNull() ?: ZoneId.systemDefault()
        return occurrences.joinToString(" · ") { epochMs ->
            nextRunFormatter.format(Instant.ofEpochMilli(epochMs).atZone(zone))
        }
    }

    private fun nextMinuteInHour(cursor: ZonedDateTime, minutes: BooleanArray): ZonedDateTime {
        for (m in cursor.minute + 1..59) {
            if (minutes[m]) return cursor.withMinute(m)
        }
        return cursor.plusHours(1).withMinute(0)
    }

    private fun parseField(field: String, min: Int, max: Int, isDow: Boolean): BooleanArray? {
        val allowed = BooleanArray(max + 1)
        val trimmed = field.trim()
        if (trimmed.isEmpty()) return null
        val parts = trimmed.split(",")
        if (parts.isEmpty()) return null
        for (rawPart in parts) {
            val part = rawPart.trim()
            if (part.isEmpty()) return null
            val stepSplit = part.split("/")
            if (stepSplit.size > 2) return null
            val step = if (stepSplit.size == 2) {
                stepSplit[1].toIntOrNull()?.takeIf { it > 0 } ?: return null
            } else {
                1
            }
            val base = stepSplit[0]
            val range = if (base == "*") {
                min..max
            } else if (base.contains("-")) {
                val bounds = base.split("-")
                if (bounds.size != 2) return null
                val startRaw = parseToken(bounds[0], isDow) ?: return null
                val endRaw = parseToken(bounds[1], isDow) ?: return null
                val start = normalizeValue(startRaw, min, max, isDow) ?: return null
                val end = normalizeValue(endRaw, min, max, isDow) ?: return null
                if (start > end) return null
                start..end
            } else {
                val valueRaw = parseToken(base, isDow) ?: return null
                val value = normalizeValue(valueRaw, min, max, isDow) ?: return null
                value..value
            }
            var v = range.first
            while (v <= range.last) {
                allowed[v] = true
                v += step
            }
        }
        return if (allowed.any { it }) allowed else null
    }

    private fun parseToken(token: String, isDow: Boolean): Int? {
        val clean = token.trim().lowercase(Locale.ROOT)
        if (isDow) {
            dayAliases[clean]?.let { return it }
        }
        return clean.toIntOrNull()
    }

    private fun normalizeValue(value: Int, min: Int, max: Int, isDow: Boolean): Int? {
        if (isDow && value == 7) return 0
        return value.takeIf { it in min..max }
    }
}
