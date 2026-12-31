package com.agentflow.mobile.ui.screens

import com.agentflow.mobile.core.model.SchedulePreviewRequest
import java.time.DayOfWeek
import java.time.Instant
import java.time.ZoneId
import java.time.ZoneOffset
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
    private val zoneAbbrFormatter = DateTimeFormatter.ofPattern("z", Locale.US)
    private val utcClockFormatter = DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT)
    private val utcDateTimeFormatter = DateTimeFormatter.ofPattern("M월 d일 HH:mm 'UTC'", Locale.KOREAN)
    private val monthAliases = mapOf(
        "jan" to 1,
        "feb" to 2,
        "mar" to 3,
        "apr" to 4,
        "may" to 5,
        "jun" to 6,
        "jul" to 7,
        "aug" to 8,
        "sep" to 9,
        "oct" to 10,
        "nov" to 11,
        "dec" to 12,
    )
    private val dayAliases = mapOf(
        "sun" to 0,
        "sunday" to 0,
        "일" to 0,
        "mon" to 1,
        "monday" to 1,
        "월" to 1,
        "tue" to 2,
        "tuesday" to 2,
        "화" to 2,
        "wed" to 3,
        "wednesday" to 3,
        "수" to 3,
        "thu" to 4,
        "thursday" to 4,
        "목" to 4,
        "fri" to 5,
        "friday" to 5,
        "금" to 5,
        "sat" to 6,
        "saturday" to 6,
        "토" to 6,
    )

    val commonTimezones: List<String> = listOf(
        "Asia/Seoul",
        "UTC",
        "America/New_York",
        "Europe/London",
        "Asia/Kolkata",
    )

    private val timezoneLabelsKo: Map<String, String> = mapOf(
        "Asia/Seoul" to "한국 시간(서울)",
        "UTC" to "UTC",
        "America/New_York" to "미국 동부(뉴욕)",
        "Europe/London" to "영국(런던)",
        "Asia/Kolkata" to "인도(콜카타)",
    )

    private val timezoneAliases: Map<String, String> = mapOf(
        "Asia/Calcutta" to "Asia/Kolkata",
        "Asia/Saigon" to "Asia/Ho_Chi_Minh",
        "Asia/Katmandu" to "Asia/Kathmandu",
        "Europe/Kiev" to "Europe/Kyiv",
    )

    private val availableZoneIds: Set<String> = ZoneId.getAvailableZoneIds()

    private val legacyFixedAliases: Set<String> = setOf(
        "kst",
        "jst",
        "pst",
        "mst",
        "cst",
        "est",
        "cet",
    )

    private val namedTimezoneOffsetsMinutes = mapOf(
        "asia/seoul" to 540,
        "asia/tokyo" to 540,
        "kst" to 540,
        "jst" to 540,
        "utc" to 0,
        "etc/utc" to 0,
        "gmt" to 0,
        "europe/london" to 0,
        "america/los_angeles" to -480,
        "pst" to -480,
        "america/denver" to -420,
        "mst" to -420,
        "america/chicago" to -360,
        "cst" to -360,
        "america/new_york" to -300,
        "est" to -300,
        "europe/berlin" to 60,
        "europe/paris" to 60,
        "cet" to 60,
        "asia/shanghai" to 480,
        "asia/singapore" to 480,
        "asia/hong_kong" to 480,
        "australia/sydney" to 600,
    )

    private val offsetRegex = Regex("""^([+-])(\d{1,2})(?::(\d{2}))?$""")

    fun normalizeTimezone(timezone: String?): String {
        val trimmed = timezone?.trim().orEmpty()
        if (trimmed.isEmpty()) return ""
        return timezoneAliases[trimmed] ?: trimmed
    }

    fun timezoneLabel(timezone: String): String {
        val canonical = normalizeTimezone(timezone)
        return timezoneLabelsKo[canonical] ?: canonical
    }

    fun resolveServerOffsetMinutes(timezone: String?): Int? {
        val trimmed = normalizeTimezone(timezone)
        if (trimmed.isEmpty()) return null
        val lower = trimmed.lowercase(Locale.ROOT)
        namedTimezoneOffsetsMinutes[lower]?.let { return it }
        val stripped = when {
            lower.startsWith("utc") -> trimmed.substring(3)
            lower.startsWith("gmt") -> trimmed.substring(3)
            else -> trimmed
        }.trim()
        val match = offsetRegex.matchEntire(stripped) ?: return null
        val sign = if (match.groupValues[1] == "-") -1 else 1
        val hours = match.groupValues[2].toIntOrNull() ?: return null
        val minutes = match.groupValues[3].takeIf { it.isNotEmpty() }?.toIntOrNull() ?: 0
        if (hours > 14 || minutes > 59) return null
        val totalMinutes = sign * (hours * 60 + minutes)
        return totalMinutes.takeIf { it in -720..840 }
    }

    private fun looksLikeFixedOffsetOrUtc(canonical: String): Boolean {
        val lower = canonical.lowercase(Locale.ROOT)
        return lower.startsWith("utc") ||
            lower.startsWith("gmt") ||
            lower.startsWith("etc/gmt") ||
            canonical.startsWith("+") ||
            canonical.startsWith("-")
    }

    fun resolveZoneId(timezone: String?): ZoneId? {
        val canonical = normalizeTimezone(timezone)
        if (canonical.isEmpty()) return null
        val lower = canonical.lowercase(Locale.ROOT)
        if (looksLikeFixedOffsetOrUtc(canonical)) {
            if (lower == "utc" || lower == "gmt") return ZoneOffset.UTC
            val offsetMinutes = resolveServerOffsetMinutes(canonical) ?: return null
            return runCatching { ZoneOffset.ofTotalSeconds(offsetMinutes * 60) }.getOrNull()
        }
        if (lower in legacyFixedAliases) {
            val offsetMinutes = namedTimezoneOffsetsMinutes[lower] ?: return null
            return runCatching { ZoneOffset.ofTotalSeconds(offsetMinutes * 60) }.getOrNull()
        }
        if (canonical in availableZoneIds) {
            return runCatching { ZoneId.of(canonical) }.getOrNull()
        }
        val offsetMinutes = namedTimezoneOffsetsMinutes[lower] ?: return null
        return runCatching { ZoneOffset.ofTotalSeconds(offsetMinutes * 60) }.getOrNull()
    }

    fun isValidIanaTimezone(timezone: String): Boolean {
        val canonical = normalizeTimezone(timezone)
        if (canonical.isEmpty()) return false
        if (canonical == "UTC" || canonical == "Etc/UTC") return true
        val lower = canonical.lowercase(Locale.ROOT)
        if (lower in legacyFixedAliases || looksLikeFixedOffsetOrUtc(canonical)) return false
        if (canonical !in availableZoneIds) return false
        return runCatching { ZoneId.of(canonical) }.isSuccess
    }

    fun formatUtcOffset(totalMinutes: Int): String? {
        if (totalMinutes !in -720..840) return null
        val sign = if (totalMinutes < 0) "-" else "+"
        val absMinutes = kotlin.math.abs(totalMinutes)
        return String.format(Locale.ROOT, "UTC%s%02d:%02d", sign, absMinutes / 60, absMinutes % 60)
    }

    fun deviceDefaultTimezone(
        systemZone: ZoneId = ZoneId.systemDefault(),
        now: Instant = Instant.now(),
    ): String {
        val id = normalizeTimezone(systemZone.id)
        if (isValidTimezone(id)) return id
        val offsetMinutes = systemZone.rules.getOffset(now).totalSeconds / 60
        return formatUtcOffset(offsetMinutes) ?: "UTC"
    }

    fun deviceDefaultIanaTimezone(
        systemZone: ZoneId = ZoneId.systemDefault(),
    ): String? {
        val id = normalizeTimezone(systemZone.id)
        return id.takeIf(::isValidIanaTimezone)
    }

    fun availableTimezones(
        initialTimezone: String?,
        defaultTimezone: String?,
        systemZone: ZoneId = ZoneId.systemDefault(),
        now: Instant = Instant.now(),
    ): List<String> = buildList {
        addAll(commonTimezones)
        val deviceZone = deviceDefaultIanaTimezone(systemZone)
        if (deviceZone != null) add(deviceZone)
        normalizeTimezone(defaultTimezone).takeIf { it.isNotEmpty() && isValidIanaTimezone(it) }?.let(::add)
        normalizeTimezone(initialTimezone).takeIf { it.isNotEmpty() && isValidIanaTimezone(it) }?.let(::add)
    }.distinct()

    fun isValidTimezone(timezone: String): Boolean = resolveZoneId(timezone) != null

    fun observesDst(timezone: String?, at: Instant = Instant.now()): Boolean {
        if (!isValidIanaTimezone(timezone.orEmpty())) return false
        val zone = resolveZoneId(timezone) ?: return false
        val rules = zone.rules
        val next = rules.nextTransition(at) ?: return false
        val limit = at.plusSeconds(366L * 86_400L)
        if (next.instant.isAfter(limit)) return false
        return rules.isDaylightSavings(next.instant) != rules.isDaylightSavings(next.instant.minusSeconds(1))
    }

    fun dstNoteFor(timezone: String?, at: Instant = Instant.now()): String? {
        if (!observesDst(timezone, at)) return null
        return "사라진 시각은 전환 직후 첫 유효 시각으로 조정합니다(예: 뉴욕 2026-03-08 02:30 → 03:00 · 07:00 UTC). 반복 시각은 첫 1회만 실행합니다(예: 뉴욕 2026-11-01 01:30 EDT · 05:30 UTC)."
    }

    fun buildPreviewRequest(
        timezoneRule: String,
        timezone: String,
        scheduleMode: String,
        timeOfDay: String?,
        daysOfWeek: List<Int>?,
        dayOfMonth: Int?,
        intervalMinutes: Int?,
        intervalHours: Int?,
        cron: String?,
    ): SchedulePreviewRequest? {
        if (timezoneRule != "local") return null
        val canonicalTz = normalizeTimezone(timezone)
        if (canonicalTz.isEmpty() || !isValidIanaTimezone(canonicalTz)) return null
        return when (val mode = scheduleMode.trim()) {
            "daily", "weekdays" -> {
                val time = normalizeTimeOfDay(timeOfDay) ?: return null
                SchedulePreviewRequest(
                    timezoneRule = "local",
                    timezone = canonicalTz,
                    scheduleMode = mode,
                    timeOfDay = time,
                )
            }
            "weekly" -> {
                val time = normalizeTimeOfDay(timeOfDay) ?: return null
                val days = daysOfWeek
                    ?.filter { it in 0..7 }
                    ?.map { (if (it == 7) 0 else it).toString() }
                    ?.distinct()
                    ?.sorted()
                    ?.takeIf { it.isNotEmpty() }
                    ?: return null
                SchedulePreviewRequest(
                    timezoneRule = "local",
                    timezone = canonicalTz,
                    scheduleMode = mode,
                    timeOfDay = time,
                    daysOfWeek = days,
                )
            }
            "monthly" -> {
                val time = normalizeTimeOfDay(timeOfDay) ?: return null
                val dom = dayOfMonth?.takeIf { it in 1..31 } ?: return null
                SchedulePreviewRequest(
                    timezoneRule = "local",
                    timezone = canonicalTz,
                    scheduleMode = mode,
                    timeOfDay = time,
                    dayOfMonth = dom,
                )
            }
            "interval" -> {
                val mins = intervalMinutes?.takeIf { it in 1..1440 }
                val hours = intervalHours?.takeIf { it in 1..24 }
                if ((mins == null) == (hours == null)) return null
                SchedulePreviewRequest(
                    timezoneRule = "local",
                    timezone = canonicalTz,
                    scheduleMode = mode,
                    intervalMinutes = mins,
                    intervalHours = hours,
                )
            }
            "custom" -> {
                val expr = cron?.trim()?.takeIf { it.isNotEmpty() && parseCron(it) != null } ?: return null
                SchedulePreviewRequest(
                    timezoneRule = "local",
                    timezone = canonicalTz,
                    scheduleMode = mode,
                    cron = expr,
                )
            }
            else -> null
        }
    }

    fun parseCronFixedTime(cron: String?): String? {
        val fields = cron?.trim()?.split(Regex("\\s+"))?.filter { it.isNotEmpty() } ?: return null
        if (fields.size != 5) return null
        val minute = fields[0].toIntOrNull()?.takeIf { it in 0..59 } ?: return null
        val hour = fields[1].toIntOrNull()?.takeIf { it in 0..23 } ?: return null
        return String.format(Locale.ROOT, "%02d:%02d", hour, minute)
    }

    fun parseCronFixedDayOfMonth(cron: String?): Int? {
        val fields = cron?.trim()?.split(Regex("\\s+"))?.filter { it.isNotEmpty() } ?: return null
        if (fields.size != 5) return null
        return fields[2].toIntOrNull()?.takeIf { it in 1..31 }
    }

    fun resolveTimeOfDay(timeOfDay: String?, cron: String?): String =
        normalizeTimeOfDay(timeOfDay)
            ?: parseCronFixedTime(cron)
            ?: "09:00"

    fun resolveDayOfMonth(dayOfMonth: Int?, cron: String?): Int =
        dayOfMonth?.takeIf { it in 1..31 }
            ?: parseCronFixedDayOfMonth(cron)
            ?: 1

    fun resolveEffectiveCron(
        mode: String?,
        timeOfDay: String?,
        daysOfWeek: List<Int>?,
        dayOfMonth: Int?,
        cron: String?,
    ): String? {
        val explicitCron = cron?.trim()?.takeIf { it.isNotEmpty() }
        val modeKey = mode?.trim().orEmpty()
        return when (modeKey) {
            "off", "first_chat", "interval" -> null
            "custom" -> explicitCron
            "daily", "weekdays" ->
                buildCronFromPreset(modeKey, resolveTimeOfDay(timeOfDay, explicitCron), daysOfWeek, dayOfMonth)
            "weekly" -> {
                val normalizedDays = daysOfWeek
                    ?.filter { it in 0..7 }
                    ?.map { if (it == 7) 0 else it }
                    ?.distinct()
                    ?.sorted()
                    .orEmpty()
                if (normalizedDays.isEmpty()) {
                    explicitCron
                        ?: buildCronFromPreset("weekdays", resolveTimeOfDay(timeOfDay, null), null, null)
                } else {
                    buildCronFromPreset("weekly", resolveTimeOfDay(timeOfDay, explicitCron), normalizedDays, null)
                }
            }
            "monthly" -> {
                val resolvedDom = resolveDayOfMonth(dayOfMonth, explicitCron)
                buildCronFromPreset("monthly", resolveTimeOfDay(timeOfDay, explicitCron), null, resolvedDom)
            }
            "" -> explicitCron
            else -> null
        }
    }

    fun normalizeTimeOfDay(raw: String?): String? {
        val match = timeRegex.matchEntire(raw?.trim().orEmpty()) ?: return null
        val hour = match.groupValues[1].toIntOrNull() ?: return null
        val minute = match.groupValues[2].toIntOrNull() ?: return null
        return String.format(Locale.ROOT, "%02d:%02d", hour, minute)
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
                    ?.filter { it in 0..7 }
                    ?.map { if (it == 7) 0 else it }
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
        val minutes = parseField(fields[0], 0, 59, FieldKind.NUMBER) ?: return null
        val hours = parseField(fields[1], 0, 23, FieldKind.NUMBER) ?: return null
        val daysOfMonth = parseField(fields[2], 1, 31, FieldKind.NUMBER) ?: return null
        val months = parseField(fields[3], 1, 12, FieldKind.MONTH) ?: return null
        val dowWide = parseField(fields[4], 0, 7, FieldKind.DOW) ?: return null
        val daysOfWeek = BooleanArray(7) { idx -> dowWide[idx] }
        if (dowWide[7]) {
            daysOfWeek[0] = true
        }
        val domRestricted = fields[2] != "*"
        val dowRestricted = fields[4] != "*"
        if (domRestricted && !dowRestricted) {
            val hasValidDate = (1..12).any { m ->
                months[m] && (1..maxDaysInMonth(m)).any { d -> daysOfMonth[d] }
            }
            if (!hasValidDate) return null
        }
        return ParsedCronSchedule(
            minutes = minutes,
            hours = hours,
            daysOfMonth = daysOfMonth,
            months = months,
            daysOfWeek = daysOfWeek,
            domRestricted = domRestricted,
            dowRestricted = dowRestricted,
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
        val zone = resolveZoneId(timezone) ?: return emptyList()
        val results = ArrayList<Long>(count)
        var cursor = Instant.ofEpochMilli(afterMs)
            .atZone(zone)
            .withSecond(0)
            .withNano(0)
            .plusMinutes(1)
        val limitYear = cursor.year + 12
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
        val zone = resolveZoneId(timezone) ?: ZoneId.systemDefault()
        return occurrences.joinToString(" · ") { epochMs ->
            nextRunFormatter.format(Instant.ofEpochMilli(epochMs).atZone(zone))
        }
    }

    fun formatServerNextRuns(occurrences: List<Long>, timezone: String): String {
        val canonical = normalizeTimezone(timezone)
        val zone = resolveZoneId(canonical) ?: ZoneOffset.UTC
        val isUtcZone = zone == ZoneOffset.UTC || zone.rules.isFixedOffset && zone.rules.getOffset(Instant.EPOCH) == ZoneOffset.UTC
        return occurrences.joinToString("\n") { epochMs ->
            val instant = Instant.ofEpochMilli(epochMs)
            val local = instant.atZone(zone)
            val utc = instant.atZone(ZoneOffset.UTC)
            val showZoneAbbr = observesDst(canonical, instant)
            val localText = if (showZoneAbbr) {
                "${nextRunFormatter.format(local)} ${zoneAbbrFormatter.format(local)}"
            } else {
                nextRunFormatter.format(local)
            }
            if (isUtcZone) {
                "$localText UTC"
            } else {
                val utcText = if (local.toLocalDate() == utc.toLocalDate()) {
                    "${utcClockFormatter.format(utc)} UTC"
                } else {
                    utcDateTimeFormatter.format(utc)
                }
                "$localText · $utcText"
            }
        }
    }

    private enum class FieldKind { NUMBER, MONTH, DOW }

    private fun maxDaysInMonth(month: Int): Int = when (month) {
        2 -> 29
        4, 6, 9, 11 -> 30
        else -> 31
    }

    private fun nextMinuteInHour(cursor: ZonedDateTime, minutes: BooleanArray): ZonedDateTime {
        for (m in cursor.minute + 1..59) {
            if (minutes[m]) return cursor.withMinute(m)
        }
        return cursor.plusHours(1).withMinute(0)
    }

    private fun parseField(field: String, min: Int, max: Int, kind: FieldKind): BooleanArray? {
        val allowed = BooleanArray(max + 1)
        val trimmed = field.trim()
        if (trimmed.isEmpty()) return null
        val parts = trimmed.split(",")
        for (rawPart in parts) {
            val part = rawPart.trim()
            if (part.isEmpty()) return null
            val stepIndex = part.indexOf('/')
            val hasStep = stepIndex >= 0
            val rangePart: String
            val step: Int
            if (hasStep) {
                if (part.indexOf('/', stepIndex + 1) >= 0) return null
                rangePart = part.substring(0, stepIndex).trim()
                val stepRaw = part.substring(stepIndex + 1).trim()
                step = stepRaw.toIntOrNull()?.takeIf { it > 0 } ?: return null
            } else {
                rangePart = part
                step = 1
            }
            val range = if (rangePart == "*") {
                min..max
            } else if (rangePart.contains("-")) {
                val dashIndex = rangePart.indexOf('-')
                if (rangePart.indexOf('-', dashIndex + 1) >= 0) return null
                val start = parseToken(rangePart.substring(0, dashIndex), kind) ?: return null
                val end = parseToken(rangePart.substring(dashIndex + 1), kind) ?: return null
                if (start < min || end > max || start > end) return null
                start..end
            } else {
                val single = parseToken(rangePart, kind) ?: return null
                if (single < min || single > max) return null
                if (hasStep) single..max else single..single
            }
            var v = range.first
            while (v <= range.last) {
                allowed[v] = true
                v += step
            }
        }
        return if (allowed.any { it }) allowed else null
    }

    private fun parseToken(token: String, kind: FieldKind): Int? {
        val clean = token.trim().lowercase(Locale.ROOT)
        if (clean.isEmpty()) return null
        return when (kind) {
            FieldKind.MONTH -> monthAliases[clean] ?: clean.toIntOrNull()
            FieldKind.DOW -> dayAliases[clean] ?: clean.toIntOrNull()
            FieldKind.NUMBER -> clean.toIntOrNull()
        }
    }
}
