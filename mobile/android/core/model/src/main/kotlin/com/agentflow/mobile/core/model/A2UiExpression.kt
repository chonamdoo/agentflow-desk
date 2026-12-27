package com.agentflow.mobile.core.model

import java.math.BigDecimal
import java.time.DateTimeException
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneOffset
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.pow

internal object A2UiExpression {
    class Unproven : RuntimeException()

    val functions = setOf(
        "formatString", "formatNumber", "formatCurrency", "formatDate", "upper", "lower", "trim", "pluralize",
        "required", "length", "regex", "email", "numeric", "and", "or", "not", "eq", "neq", "gt", "gte", "lt", "lte", "if",
    )

    private const val MAX_DEPTH = 16
    private const val MAX_CHARS = 4096
    private const val MAX_PLACEHOLDERS = 64
    private const val SAFE_INTEGER = 9_007_199_254_740_992.0

    private val decimal = Regex("""[+-]?(\d+(\.\d+)?|\.\d+)([eE][+-]?\d+)?""")
    private val identifier = Regex("""[A-Za-z_][A-Za-z0-9_]*""")
    private val emailLocal = Regex("""[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}""")
    private val emailLabel = Regex("""[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?""")
    private val dateTime = Regex(
        """(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d{1,9})?)?([Zz]|[+-]\d{2}:\d{2})?)?""",
    )

    fun evaluate(raw: Any?, model: Map<String, Any?>, depth: Int = 0): Any? {
        if (depth > MAX_DEPTH) throw Unproven()
        if (raw !is Map<*, *>) return raw
        val path = raw["@path"]
        if (path is String) return A2UiJsonPointer.resolve(model, path)
        val name = raw["@call"] as? String ?: return raw
        val args = (raw["args"] as? Map<*, *>).orEmpty()
        fun required(key: String): Any? = if (args.containsKey(key)) args[key] else throw Unproven()
        fun value(item: Any?): Any? = evaluate(item, model, depth + 1)
        fun arg(key: String): Any? = value(required(key))
        fun flag(item: Any?): Boolean = value(item) as? Boolean ?: throw Unproven()
        return when (name) {
            "if" -> {
                val then = required("then")
                if (flag(required("condition"))) value(then) else value(args["else"])
            }
            "and", "or" -> {
                val items = (required("values") as? List<*>)?.takeIf { it.isNotEmpty() } ?: throw Unproven()
                val flags = items.map(::flag)
                if (name == "and") flags.all { it } else flags.any { it }
            }
            "not" -> !flag(required("value"))
            "eq", "neq", "gt", "gte", "lt", "lte" -> {
                if (args.size != 2) throw Unproven()
                val pair = listOf("a" to "b", "left" to "right")
                    .firstOrNull { args.containsKey(it.first) && args.containsKey(it.second) } ?: throw Unproven()
                compare(name, value(args[pair.first]), value(args[pair.second]))
            }
            "formatString" -> format(text(arg("value")), model, args.mapValues { value(it.value) })
            "upper" -> text(arg("value")).uppercase()
            "lower" -> text(arg("value")).lowercase()
            "trim" -> text(arg("value")).trim()
            "pluralize" -> {
                val count = number(arg("count")) ?: throw Unproven()
                val forms = listOf("zero", "one", "other")
                    .associateWith { key -> if (args.containsKey(key)) value(args[key]) as? String ?: throw Unproven() else null }
                val other = forms["other"] ?: throw Unproven()
                val form = when (count) {
                    0.0 -> forms["zero"]
                    1.0 -> forms["one"]
                    else -> null
                } ?: other
                form.replace("{count}", canonical(count))
            }
            "formatNumber", "formatCurrency" -> {
                val amount = number(arg("value"))?.takeIf { abs(it) <= 1e15 } ?: throw Unproven()
                val grouping = if (args.containsKey("grouping")) flag(args["grouping"]) else true
                fun places(max: Int): Int? = if (!args.containsKey("decimals")) {
                    null
                } else {
                    number(value(args["decimals"]))
                        ?.takeIf { it >= 0.0 && it % 1.0 == 0.0 && it <= max }
                        ?.toInt() ?: throw Unproven()
                }
                if (name == "formatNumber") return decimals(amount, places(10), grouping)
                val code = arg("currency") as? String ?: throw Unproven()
                if (code.length != 3 || code.any { it !in 'A'..'Z' }) throw Unproven()
                val formatted = decimals(amount, places(6) ?: if (code == "KRW" || code == "JPY") 0 else 2, grouping)
                val symbol = when (code) {
                    "USD" -> "$"
                    "KRW" -> "₩"
                    "EUR" -> "€"
                    "GBP" -> "£"
                    "JPY" -> "¥"
                    else -> "$code "
                }
                if (formatted.startsWith("-")) "-$symbol${formatted.drop(1)}" else "$symbol$formatted"
            }
            "formatDate" -> date(arg("value"), if (args.containsKey("format")) arg("format") as? String ?: throw Unproven() else "yyyy-MM-dd")
            "required" -> when (val item = arg("value")) {
                null -> false
                is String -> item.isNotBlank()
                is Boolean -> item
                is Number -> item.toDouble().isFinite()
                is List<*> -> item.isNotEmpty()
                is Map<*, *> -> item.isNotEmpty()
                else -> false
            }
            "length" -> {
                val bounds = listOf("min", "max").map { key ->
                    if (!args.containsKey(key)) return@map null
                    number(value(args[key]))?.takeIf { it >= 0.0 && it % 1.0 == 0.0 } ?: throw Unproven()
                }
                val (min, max) = bounds[0] to bounds[1]
                if ((min == null && max == null) || (min != null && max != null && min > max)) throw Unproven()
                val size = when (val item = arg("value")) {
                    null -> 0
                    is String -> item.codePointCount(0, item.length)
                    is List<*> -> item.size
                    else -> throw Unproven()
                }
                (min == null || size >= min) && (max == null || size <= max)
            }
            "email" -> isEmail(text(arg("value")).trim())
            "numeric" -> {
                fun bound(key: String): Double? = if (args.containsKey(key)) {
                    (value(args[key]) as? Number)?.toDouble()?.takeIf { it.isFinite() } ?: throw Unproven()
                } else {
                    null
                }
                val min = bound("min")
                val max = bound("max")
                if (min != null && max != null && min > max) throw Unproven()
                val integer = if (args.containsKey("integer")) flag(args["integer"]) else false
                val item = number(arg("value")) ?: return false
                (min == null || item >= min) && (max == null || item <= max) && (!integer || item % 1.0 == 0.0)
            }
            else -> throw Unproven()
        }
    }

    fun number(value: Any?): Double? = when (value) {
        is Number -> value.toDouble()
        is String -> value.trim().takeIf(decimal::matches)?.toDoubleOrNull()
        else -> null
    }?.takeIf { it.isFinite() }

    fun text(value: Any?): String = when (value) {
        null -> ""
        is String -> value
        is Boolean -> value.toString()
        is Double -> canonical(value)
        is Float -> canonical(value.toDouble())
        is Number -> value.toString()
        else -> throw Unproven()
    }

    private fun canonical(value: Double): String = when {
        !value.isFinite() -> ""
        value == 0.0 -> "0"
        value % 1.0 == 0.0 && abs(value) < SAFE_INTEGER -> value.toLong().toString()
        else -> BigDecimal(value.toString()).stripTrailingZeros().toPlainString()
    }

    private fun compare(name: String, left: Any?, right: Any?): Boolean {
        if (name == "eq" || name == "neq") return (comparable(left) == comparable(right)) == (name == "eq")
        val a = number(left) ?: throw Unproven()
        val b = number(right) ?: throw Unproven()
        return when (name) {
            "gt" -> a > b
            "gte" -> a >= b
            "lt" -> a < b
            else -> a <= b
        }
    }

    private fun comparable(value: Any?): Any? = when (value) {
        is Number -> value.toDouble()
        is List<*> -> value.map(::comparable)
        is Map<*, *> -> value.mapValues { comparable(it.value) }
        else -> value
    }

    private fun format(template: String, model: Map<String, Any?>, args: Map<*, Any?>): String {
        if (template.length > MAX_CHARS) throw Unproven()
        val out = StringBuilder()
        var index = 0
        var placeholders = 0
        while (index < template.length) {
            if (template.startsWith("\\\${", index)) {
                out.append("\${")
                index += 3
            } else if (template.startsWith("\${", index)) {
                val end = template.indexOf('}', index + 2)
                if (end < 0 || ++placeholders > MAX_PLACEHOLDERS) throw Unproven()
                val name = template.substring(index + 2, end).trim()
                out.append(
                    when {
                        name.startsWith("/") -> text(A2UiJsonPointer.resolve(model, name))
                        !identifier.matches(name) -> throw Unproven()
                        name == "value" -> ""
                        else -> text(args[name])
                    },
                )
                index = end + 1
            } else {
                out.append(template[index])
                index += 1
            }
            if (out.length > MAX_CHARS) throw Unproven()
        }
        return out.toString()
    }

    private fun decimals(value: Double, places: Int?, grouping: Boolean): String {
        val parts = if (places != null) {
            val scaled = BigDecimal(floor(abs(value) * 10.0.pow(places) + 0.5)).toBigInteger().toString().padStart(places + 1, '0')
            scaled.dropLast(places) to scaled.takeLast(places)
        } else {
            val plain = canonical(abs(value))
            plain.substringBefore('.') to plain.substringAfter('.', "")
        }
        val (whole, fraction) = parts
        val grouped = if (grouping) whole.reversed().chunked(3).joinToString(",").reversed() else whole
        val sign = if (value < 0 && (whole + fraction).any { it != '0' }) "-" else ""
        return sign + grouped + if (fraction.isEmpty()) "" else ".$fraction"
    }

    private fun date(value: Any?, pattern: String): String {
        if (pattern.length > 64) throw Unproven()
        val moment = try {
            when (value) {
                is Number -> LocalDateTime.ofInstant(Instant.ofEpochMilli(value.toLong()), ZoneOffset.UTC)
                is String -> parse(value.trim())
                else -> throw Unproven()
            }
        } catch (invalid: DateTimeException) {
            throw Unproven()
        }
        if (moment.year !in 1..9999) throw Unproven()
        val expanded = when (pattern) {
            "date", "short" -> "yyyy-MM-dd"
            "datetime", "medium" -> "yyyy-MM-dd HH:mm"
            "iso" -> "yyyy-MM-ddTHH:mm:ssZ"
            "time" -> "HH:mm"
            else -> pattern
        }
        val fields = mapOf(
            "yyyy" to "%04d".format(moment.year),
            "MM" to "%02d".format(moment.monthValue),
            "dd" to "%02d".format(moment.dayOfMonth),
            "HH" to "%02d".format(moment.hour),
            "mm" to "%02d".format(moment.minute),
            "ss" to "%02d".format(moment.second),
        )
        return Regex("yyyy|MM|dd|HH|mm|ss").replace(expanded) { fields.getValue(it.value) }
    }

    private fun parse(raw: String): LocalDateTime {
        val match = dateTime.matchEntire(raw) ?: throw Unproven()
        fun part(index: Int): Int = match.groupValues[index].ifEmpty { "0" }.toInt()
        val local = LocalDateTime.of(part(1), part(2), part(3), part(4), part(5), part(6))
        val zone = match.groupValues[7]
        if (zone.isEmpty()) return local
        return LocalDateTime.ofInstant(local.toInstant(ZoneOffset.of(zone.uppercase())), ZoneOffset.UTC)
    }

    private fun isEmail(value: String): Boolean {
        if (value.length > 254 || value.count { it == '@' } != 1) return false
        val local = value.substringBefore('@')
        val labels = value.substringAfter('@').split('.')
        if (!emailLocal.matches(local) || local.startsWith('.') || local.endsWith('.') || ".." in local) return false
        return labels.size >= 2 && labels.all(emailLabel::matches) && labels.last().let { it.length >= 2 && it.all(Char::isLetter) }
    }
}
