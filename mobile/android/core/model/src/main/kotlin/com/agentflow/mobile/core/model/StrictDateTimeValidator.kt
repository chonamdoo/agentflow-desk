package com.agentflow.mobile.core.model

sealed interface DateTimeValidationResult {
    data object Valid : DateTimeValidationResult
    data class Invalid(val reasonKo: String) : DateTimeValidationResult
}

/**
 * Pure calendar/time validator rejecting impossible dates and times
 * (e.g. Feb 30, non-leap Feb 29, month 13, day 0, hour 25) and bounded paging helpers.
 */
object StrictDateTimeValidator {
    fun isLeapYear(year: Int): Boolean =
        (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)

    fun daysInMonth(year: Int, month: Int): Int = when (month) {
        1, 3, 5, 7, 8, 10, 12 -> 31
        4, 6, 9, 11 -> 30
        2 -> if (isLeapYear(year)) 29 else 28
        else -> 0
    }

    fun isValidIsoDate(raw: String): Boolean = validateIsoDate(raw) is DateTimeValidationResult.Valid

    fun isValidTimeOfDay(raw: String): Boolean = validateTimeOfDay(raw) is DateTimeValidationResult.Valid

    fun isValidIsoDateTime(raw: String): Boolean = validateIsoDateTime(raw) is DateTimeValidationResult.Valid

    fun validateIsoDate(raw: String): DateTimeValidationResult {
        val trimmed = raw.trim()
        val parts = trimmed.split('-')
        if (parts.size != 3 || parts[0].length != 4 || parts[1].length != 2 || parts[2].length != 2) {
            return DateTimeValidationResult.Invalid("날짜 형식은 YYYY-MM-DD여야 합니다")
        }
        val year = parts[0].toIntOrNull()
            ?: return DateTimeValidationResult.Invalid("올바른 연도가 아닙니다")
        val month = parts[1].toIntOrNull()
            ?: return DateTimeValidationResult.Invalid("올바른 월이 아닙니다")
        val day = parts[2].toIntOrNull()
            ?: return DateTimeValidationResult.Invalid("올바른 일이 아닙니다")
        if (year !in 1..9999) {
            return DateTimeValidationResult.Invalid("연도 범위를 벗어났습니다 ($year)")
        }
        if (month !in 1..12) {
            return DateTimeValidationResult.Invalid("월은 1부터 12 사이여야 합니다 ($month)")
        }
        val maxDay = daysInMonth(year, month)
        if (day !in 1..maxDay) {
            return DateTimeValidationResult.Invalid("${year}년 ${month}월은 ${maxDay}일까지입니다 ($day)")
        }
        return DateTimeValidationResult.Valid
    }

    fun validateTimeOfDay(raw: String): DateTimeValidationResult {
        val trimmed = raw.trim()
        val parts = trimmed.split(':')
        if (parts.size !in 2..3 || parts.any { it.length != 2 }) {
            return DateTimeValidationResult.Invalid("시각 형식은 HH:MM 또는 HH:MM:SS여야 합니다")
        }
        val hour = parts[0].toIntOrNull()
            ?: return DateTimeValidationResult.Invalid("올바른 시가 아닙니다")
        val minute = parts[1].toIntOrNull()
            ?: return DateTimeValidationResult.Invalid("올바른 분이 아닙니다")
        val second = if (parts.size == 3) {
            parts[2].toIntOrNull() ?: return DateTimeValidationResult.Invalid("올바른 초가 아닙니다")
        } else {
            0
        }
        if (hour !in 0..23) {
            return DateTimeValidationResult.Invalid("시는 0부터 23 사이여야 합니다 ($hour)")
        }
        if (minute !in 0..59) {
            return DateTimeValidationResult.Invalid("분은 0부터 59 사이여야 합니다 ($minute)")
        }
        if (second !in 0..59) {
            return DateTimeValidationResult.Invalid("초는 0부터 59 사이여야 합니다 ($second)")
        }
        return DateTimeValidationResult.Valid
    }

    fun validateIsoDateTime(raw: String): DateTimeValidationResult {
        val trimmed = raw.trim()
        val sepIndex = trimmed.indexOfFirst { it == 'T' || it == 't' || it == ' ' }
        if (sepIndex <= 0 || sepIndex >= trimmed.lastIndex) {
            return DateTimeValidationResult.Invalid("날짜와 시각은 T 또는 공백으로 구분해야 합니다")
        }
        val datePart = trimmed.substring(0, sepIndex)
        val dateCheck = validateIsoDate(datePart)
        if (dateCheck is DateTimeValidationResult.Invalid) return dateCheck

        val timeAndZone = trimmed.substring(sepIndex + 1)
        val (timePart, zoneCheck) = splitTimeAndZone(timeAndZone)
        if (zoneCheck is DateTimeValidationResult.Invalid) return zoneCheck
        val cleanTime = timePart.substringBefore('.')
        if (timePart.contains('.')) {
            val frac = timePart.substringAfter('.')
            if (frac.isEmpty() || !frac.all { it.isDigit() }) {
                return DateTimeValidationResult.Invalid("소수점 이하 시각 형식이 올바르지 않습니다")
            }
        }
        return validateTimeOfDay(cleanTime)
    }

    fun validateDateRange(from: String, to: String): DateTimeValidationResult {
        val fromResult = validateIsoDate(from)
        if (fromResult is DateTimeValidationResult.Invalid) return fromResult
        val toResult = validateIsoDate(to)
        if (toResult is DateTimeValidationResult.Invalid) return toResult
        if (from.trim() > to.trim()) {
            return DateTimeValidationResult.Invalid("시작 날짜가 종료 날짜보다 늦을 수 없습니다")
        }
        return DateTimeValidationResult.Valid
    }

    private fun splitTimeAndZone(timeAndZone: String): Pair<String, DateTimeValidationResult> {
        if (timeAndZone.endsWith("Z") || timeAndZone.endsWith("z")) {
            return timeAndZone.dropLast(1) to DateTimeValidationResult.Valid
        }
        val plusIdx = timeAndZone.indexOf('+')
        val minusIdx = timeAndZone.indexOf('-')
        val zoneIdx = when {
            plusIdx > 0 -> plusIdx
            minusIdx > 0 -> minusIdx
            else -> return timeAndZone to DateTimeValidationResult.Valid
        }
        val offset = timeAndZone.substring(zoneIdx + 1)
        val offsetParts = offset.split(':')
        if (offsetParts.size != 2 || offsetParts[0].length != 2 || offsetParts[1].length != 2) {
            return "" to DateTimeValidationResult.Invalid("시간대 오프셋 형식이 올바르지 않습니다")
        }
        val offHour = offsetParts[0].toIntOrNull()
            ?: return "" to DateTimeValidationResult.Invalid("시간대 오프셋 시가 올바르지 않습니다")
        val offMin = offsetParts[1].toIntOrNull()
            ?: return "" to DateTimeValidationResult.Invalid("시간대 오프셋 분이 올바르지 않습니다")
        if (offHour !in 0..23 || offMin !in 0..59) {
            return "" to DateTimeValidationResult.Invalid("시간대 오프셋 범위가 올바르지 않습니다")
        }
        return timeAndZone.substring(0, zoneIdx) to DateTimeValidationResult.Valid
    }
}

object BoundedPaging {
    const val DEFAULT_LIMIT = 50
    const val DEFAULT_MESSAGE_LIMIT = 100
    const val MAX_LIMIT = 100
    const val MAX_CONCURRENT_MEDIA_LOADS = 4

    fun clampLimit(limit: Int?, defaultLimit: Int = DEFAULT_LIMIT, maxLimit: Int = MAX_LIMIT): Int =
        (limit ?: defaultLimit).coerceIn(1, maxLimit)

    fun clampPage(page: Int?): Int = (page ?: 1).coerceAtLeast(1)
}
