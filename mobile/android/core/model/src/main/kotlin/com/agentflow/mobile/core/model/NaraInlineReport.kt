@file:UseSerializers(ImmutableListSerializer::class)

package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable
import java.util.Locale
import kotlin.math.abs
import kotlin.math.floor
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.Serializable
import kotlinx.serialization.UseSerializers
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.longOrNull

@Serializable
enum class NaraInlineReportRole(val wireValue: String, val labelKo: String) {
    KPI("kpi", "핵심 수치"),
    COMPARISON("comparison", "비교"),
    PROGRESS("progress", "진행률"),
    TABLE("table", "표");

    companion object {
        fun fromWire(raw: String?): NaraInlineReportRole? =
            entries.firstOrNull { it.wireValue == raw?.trim() }
    }
}

@Immutable
@Serializable
data class NaraInlineReportKpiItem(
    val label: String,
    val value: Double,
    val unit: String,
    val baseline: Double? = null,
    val delta: Double? = null,
    val deltaPct: Double? = null,
)

@Immutable
@Serializable
data class NaraInlineReportComparisonItem(
    val label: String,
    val value: Double,
    val barBps: Int,
)

@Immutable
@Serializable
data class NaraInlineReportProgressItem(
    val label: String,
    val current: Long,
    val total: Long,
    val barBps: Int,
    val display: String,
    val isComplete: Boolean,
)

@Immutable
@Serializable
sealed interface NaraInlineReport {
    val role: NaraInlineReportRole
    val source: String
    val asOf: String?

    @Immutable
    @Serializable
    data class Kpi(
        override val source: String,
        override val asOf: String? = null,
        val items: ImmutableList<NaraInlineReportKpiItem>,
    ) : NaraInlineReport {
        override val role: NaraInlineReportRole = NaraInlineReportRole.KPI
    }

    @Immutable
    @Serializable
    data class Comparison(
        override val source: String,
        override val asOf: String? = null,
        val unit: String,
        val barBps: ImmutableList<Int>,
        val items: ImmutableList<NaraInlineReportComparisonItem>,
    ) : NaraInlineReport {
        override val role: NaraInlineReportRole = NaraInlineReportRole.COMPARISON
    }

    @Immutable
    @Serializable
    data class Progress(
        override val source: String,
        override val asOf: String? = null,
        val barBps: ImmutableList<Int>,
        val items: ImmutableList<NaraInlineReportProgressItem>,
    ) : NaraInlineReport {
        override val role: NaraInlineReportRole = NaraInlineReportRole.PROGRESS
    }

    @Immutable
    @Serializable
    data class Table(
        override val source: String,
        override val asOf: String? = null,
    ) : NaraInlineReport {
        override val role: NaraInlineReportRole = NaraInlineReportRole.TABLE
    }
}

data class NaraInlineReportTableFallback(
    val title: String,
    val columns: ImmutableList<String>,
    val rows: ImmutableList<ImmutableList<String>>,
)

object NaraInlineReportParser {
    const val PRESENTATION_V1 = "report.v1"
    const val PRESENTATION_PREFIX = "report."
    const val CATALOG_ID = "agentflow.a2ui.v1"
    const val WIRE_VERSION = "1.0"
    const val MAX_BAR_BPS = 10_000
    const val MAX_VALUE_ABS = 1_000_000_000_000.0
    const val MAX_PROGRESS_TOTAL = 1_000_000_000L
    const val MAX_KPI_ITEMS = 4
    const val MIN_COMPARISON_ITEMS = 2
    const val MAX_COMPARISON_ITEMS = 8
    const val MAX_PROGRESS_ITEMS = 6
    const val MAX_TABLE_COLUMNS = 6
    const val MAX_TABLE_ROWS = 12
    const val MAX_TITLE_CHARS = 80
    const val MAX_SOURCE_CHARS = 120
    const val MAX_AS_OF_CHARS = 35
    const val MAX_LABEL_CHARS = 40
    const val MAX_UNIT_CHARS = 16
    const val MAX_COLUMN_CHARS = 24
    const val MAX_CELL_CHARS = 96
    const val MAX_INPUT_BYTES = 16_384
    const val MAX_COMPILED_BLOCKS_BYTES = 98_304

    val ALLOWED_COMPONENTS: Set<String> = setOf("Card", "Column", "Row", "Text", "Divider")

    private val commonReportKeys = setOf("role", "source", "asOf")
    private val kpiReportKeys = commonReportKeys + "items"
    private val kpiItemKeys = setOf("label", "value", "unit", "baseline", "delta", "deltaPct")
    private val comparisonReportKeys = commonReportKeys + setOf("unit", "barBps", "items")
    private val comparisonItemKeys = setOf("label", "value", "barBps")
    private val progressReportKeys = commonReportKeys + setOf("barBps", "items")
    private val progressItemKeys = setOf("label", "current", "total", "barBps", "display", "isComplete")
    private val forgedKeys = setOf("surfaceTrust", "trustLevel", "approvalId", "approvalToken", "action", "status")
    private val authorityTitleMarkers = listOf("nara 검증 요약", "agentflow 검증 요약", "actiondescriptor")
    private val htmlOrUrlPattern = Regex("(?i)(<\\s*/?\\s*(script|iframe|object|embed|svg|img|style|link)\\b|https?://|javascript:|data:text/html)")
    private val secretPattern = Regex(
        "(?i)(authorization\\s*:\\s*bearer\\s+\\S+|password\\s*[=:]\\s*\\S+|api[_-]?key\\s*[=:]\\s*\\S+|private\\s+key|bearer\\s+[a-z0-9._-]{12,})",
    )
    private val numericCellPattern = Regex("^[+-]?\\d+(?:[.,]\\d+)*(?:\\s*(?:%|ms|s|건/초|건|회|개|KB|MB|GB|bps))?$")

    fun isReportPresentation(presentation: String?): Boolean =
        presentation?.trim()?.startsWith(PRESENTATION_PREFIX) == true

    fun clampBarBps(value: Int): Int = value.coerceIn(0, MAX_BAR_BPS)

    fun barFraction(barBps: Int): Float = clampBarBps(barBps) / MAX_BAR_BPS.toFloat()

    fun isNumericCell(text: String): Boolean {
        val trimmed = text.trim()
        return trimmed.isNotEmpty() && (trimmed == "—" || numericCellPattern.matches(trimmed))
    }

    fun formatNumber(value: Double): String {
        if (!value.isFinite()) return "—"
        val normalized = if (value == 0.0) 0.0 else value
        return if (abs(normalized) <= MAX_VALUE_ABS && normalized == floor(normalized)) {
            normalized.toLong().toString()
        } else {
            normalized.toBigDecimal().stripTrailingZeros().toPlainString()
        }
    }

    fun formatValueWithUnit(value: Double, unit: String): String {
        val number = formatNumber(value)
        return if (unit.isBlank()) number else "$number $unit"
    }

    fun formatSignedDelta(value: Double, unit: String): String {
        val prefix = if (value > 0.0) "+" else ""
        val number = formatNumber(value)
        return if (unit.isBlank()) "$prefix$number" else "$prefix$number $unit"
    }

    fun formatSignedPct(value: Double): String {
        val normalized = if (value == 0.0) 0.0 else value
        val prefix = if (normalized > 0.0) "+" else ""
        return "$prefix${String.format(Locale.ROOT, "%.1f", normalized)}%"
    }

    fun parseFallbackTable(block: JsonObject): NaraInlineReportTableFallback {
        val title = block.nonNullString("title").orEmpty().trim()
        val columns = (block["columns"] as? JsonArray)
            .orEmpty()
            .mapNotNull { (it as? JsonPrimitive)?.takeIf(JsonPrimitive::isString)?.content }
            .toImmutableList()
        val rows = (block["rows"] as? JsonArray)
            .orEmpty()
            .mapNotNull { rowEl ->
                val arr = rowEl as? JsonArray ?: return@mapNotNull null
                arr.map { cell -> (cell as? JsonPrimitive)?.contentOrNull.orEmpty() }.toImmutableList()
            }
            .toImmutableList()
        return NaraInlineReportTableFallback(
            title = title,
            columns = columns,
            rows = rows,
        )
    }

    fun parseReport(entry: JsonObject): NaraInlineReport? {
        val presentation = entry.nonNullString("presentation")?.trim()
        if (presentation != PRESENTATION_V1) return null
        if (entry.keys.any { it in forgedKeys }) return null

        val block = entry["block"] as? JsonObject ?: return null
        if (block.nonNullString("kind") != "table") return null
        if (block.keys.any { it in forgedKeys }) return null
        val title = block.nonNullString("title")?.trim().orEmpty()
        if (isAuthorityTitle(title) || hasHostileOrSecret(title)) return null

        val a2ui = entry["a2ui"] as? JsonObject ?: return null
        if (!isValidSurfaceHeader(a2ui)) return null

        val dataModel = a2ui["dataModel"] as? JsonObject ?: return null
        val report = dataModel["report"] as? JsonObject ?: return null
        if (report.keys.any { it in forgedKeys }) return null

        val role = NaraInlineReportRole.fromWire(report.nonNullString("role")) ?: return null
        val source = report.nonNullString("source")?.trim() ?: return null
        if (source.isEmpty() || source.length > MAX_SOURCE_CHARS || hasHostileOrSecret(source)) return null

        val asOf = if ("asOf" in report && report["asOf"] !is JsonNull) {
            val raw = report.nonNullString("asOf")?.trim() ?: return null
            if (raw.isEmpty() || raw.length > MAX_AS_OF_CHARS || hasHostileOrSecret(raw)) return null
            raw
        } else {
            null
        }

        return when (role) {
            NaraInlineReportRole.KPI -> parseKpi(report, source, asOf)
            NaraInlineReportRole.COMPARISON -> parseComparison(report, source, asOf)
            NaraInlineReportRole.PROGRESS -> parseProgress(report, source, asOf)
            NaraInlineReportRole.TABLE -> parseTable(report, block, source, asOf)
        }
    }

    fun isSafeInputCandidate(input: JsonObject): Boolean {
        val compactBytes = input.toString().encodeToByteArray().size
        if (compactBytes > MAX_INPUT_BYTES) return false
        if (input.keys.any { it in forgedKeys }) return false
        val version = input.strictLong("version") ?: return false
        if (version != 1L) return false
        val allowedRoot = setOf("version", "title", "source", "asOf", "kpis", "comparison", "progress", "table")
        if (!input.keys.all { it in allowedRoot }) return false
        val title = input.nonNullString("title")?.trim() ?: return false
        if (title.isEmpty() || title.length > MAX_TITLE_CHARS || isAuthorityTitle(title) || hasHostileOrSecret(title)) return false
        val source = input.nonNullString("source")?.trim() ?: return false
        if (source.isEmpty() || source.length > MAX_SOURCE_CHARS || hasHostileOrSecret(source)) return false
        val kpis = input["kpis"] as? JsonArray
        val comparison = input["comparison"] as? JsonObject
        val progress = input["progress"] as? JsonArray
        val table = input["table"] as? JsonObject
        if (kpis == null && comparison == null && progress == null && table == null) return false
        if (kpis != null && !isValidKpiInput(kpis)) return false
        if (comparison != null && !isValidComparisonInput(comparison)) return false
        if (progress != null && !isValidProgressInput(progress)) return false
        if (table != null && !isValidTableInput(table)) return false
        return true
    }

    private fun isValidKpiInput(kpis: JsonArray): Boolean {
        if (kpis.isEmpty() || kpis.size > MAX_KPI_ITEMS) return false
        for (el in kpis) {
            val obj = el as? JsonObject ?: return false
            if (!obj.keys.all { it in setOf("label", "value", "unit", "baseline") }) return false
            val label = obj.nonNullString("label")?.trim() ?: return false
            if (label.isEmpty() || label.length > MAX_LABEL_CHARS || hasHostileOrSecret(label)) return false
            val unit = obj.nonNullString("unit")?.trim() ?: return false
            if (unit.isEmpty() || unit.length > MAX_UNIT_CHARS || hasHostileOrSecret(unit)) return false
            val value = obj.strictFiniteDouble("value") ?: return false
            if (abs(value) > MAX_VALUE_ABS) return false
            if ("baseline" in obj && obj["baseline"] !is JsonNull) {
                val baseline = obj.strictFiniteDouble("baseline") ?: return false
                if (abs(baseline) > MAX_VALUE_ABS) return false
            }
        }
        return true
    }

    private fun isValidComparisonInput(comp: JsonObject): Boolean {
        if (!comp.keys.all { it in setOf("title", "unit", "items") }) return false
        val title = comp.nonNullString("title")?.trim() ?: return false
        if (title.isEmpty() || title.length > MAX_TITLE_CHARS || isAuthorityTitle(title) || hasHostileOrSecret(title)) return false
        val unit = comp.nonNullString("unit")?.trim() ?: return false
        if (unit.isEmpty() || unit.length > MAX_UNIT_CHARS || hasHostileOrSecret(unit)) return false
        val items = comp["items"] as? JsonArray ?: return false
        if (items.size !in MIN_COMPARISON_ITEMS..MAX_COMPARISON_ITEMS) return false
        val labels = mutableSetOf<String>()
        for (el in items) {
            val obj = el as? JsonObject ?: return false
            if (!obj.keys.all { it in setOf("label", "value") }) return false
            val label = obj.nonNullString("label")?.trim() ?: return false
            if (label.isEmpty() || label.length > MAX_LABEL_CHARS || !labels.add(label) || hasHostileOrSecret(label)) return false
            val value = obj.strictFiniteDouble("value") ?: return false
            if (value < 0.0 || value > MAX_VALUE_ABS) return false
        }
        return true
    }

    private fun isValidProgressInput(progress: JsonArray): Boolean {
        if (progress.isEmpty() || progress.size > MAX_PROGRESS_ITEMS) return false
        for (el in progress) {
            val obj = el as? JsonObject ?: return false
            if (!obj.keys.all { it in setOf("label", "current", "total") }) return false
            val label = obj.nonNullString("label")?.trim() ?: return false
            if (label.isEmpty() || label.length > MAX_LABEL_CHARS || hasHostileOrSecret(label)) return false
            val current = obj.strictLong("current") ?: return false
            val total = obj.strictLong("total") ?: return false
            if (total !in 1L..MAX_PROGRESS_TOTAL || current !in 0L..total) return false
        }
        return true
    }

    private fun isValidTableInput(table: JsonObject): Boolean {
        if (!table.keys.all { it in setOf("columns", "rows") }) return false
        val cols = table["columns"] as? JsonArray ?: return false
        if (cols.isEmpty() || cols.size > MAX_TABLE_COLUMNS) return false
        val seenCols = mutableSetOf<String>()
        for (c in cols) {
            val text = (c as? JsonPrimitive)?.takeIf(JsonPrimitive::isString)?.content?.trim() ?: return false
            if (text.isEmpty() || text.length > MAX_COLUMN_CHARS || !seenCols.add(text) || hasHostileOrSecret(text)) return false
        }
        val rows = table["rows"] as? JsonArray ?: return false
        if (rows.isEmpty() || rows.size > MAX_TABLE_ROWS) return false
        for (r in rows) {
            val row = r as? JsonArray ?: return false
            if (row.size != cols.size) return false
            for (cell in row) {
                val text = (cell as? JsonPrimitive)?.takeIf(JsonPrimitive::isString)?.content ?: return false
                if (text.length > MAX_CELL_CHARS || hasHostileOrSecret(text)) return false
            }
        }
        return true
    }

    private fun isValidSurfaceHeader(a2ui: JsonObject): Boolean {
        val version = a2ui.nonNullString("version") ?: return false
        if (version != WIRE_VERSION) return false
        val catalogId = a2ui.nonNullString("catalogId") ?: return false
        if (catalogId != CATALOG_ID) return false
        val components = a2ui["components"] as? JsonArray ?: return false
        if (components.isEmpty()) return false
        for (el in components) {
            val node = el as? JsonObject ?: return false
            val comp = node.nonNullString("component") ?: return false
            if (comp !in ALLOWED_COMPONENTS) return false
        }
        return true
    }

    private fun parseKpi(report: JsonObject, source: String, asOf: String?): NaraInlineReport.Kpi? {
        if (!report.keys.all { it in kpiReportKeys }) return null
        val rawItems = report["items"] as? JsonArray ?: return null
        if (rawItems.isEmpty() || rawItems.size > MAX_KPI_ITEMS) return null
        val items = mutableListOf<NaraInlineReportKpiItem>()
        for (el in rawItems) {
            val obj = el as? JsonObject ?: return null
            if (!obj.keys.all { it in kpiItemKeys }) return null
            val label = obj.nonNullString("label")?.trim() ?: return null
            if (label.isEmpty() || label.length > MAX_LABEL_CHARS || hasHostileOrSecret(label)) return null
            val unit = obj.nonNullString("unit")?.trim() ?: return null
            if (unit.isEmpty() || unit.length > MAX_UNIT_CHARS || hasHostileOrSecret(unit)) return null
            val value = obj.strictFiniteDouble("value") ?: return null
            if (abs(value) > MAX_VALUE_ABS) return null
            val baseline = if ("baseline" in obj && obj["baseline"] !is JsonNull) {
                val b = obj.strictFiniteDouble("baseline") ?: return null
                if (abs(b) > MAX_VALUE_ABS) return null
                b
            } else {
                null
            }
            val delta = if ("delta" in obj && obj["delta"] !is JsonNull) {
                if (baseline == null) return null
                obj.strictFiniteDouble("delta") ?: return null
            } else {
                null
            }
            val deltaPct = if ("deltaPct" in obj && obj["deltaPct"] !is JsonNull) {
                if (baseline == null || baseline <= 0.0) return null
                obj.strictFiniteDouble("deltaPct") ?: return null
            } else {
                null
            }
            items.add(
                NaraInlineReportKpiItem(
                    label = label,
                    value = value,
                    unit = unit,
                    baseline = baseline,
                    delta = delta,
                    deltaPct = deltaPct,
                ),
            )
        }
        return NaraInlineReport.Kpi(source = source, asOf = asOf, items = items.toImmutableList())
    }

    private fun parseComparison(report: JsonObject, source: String, asOf: String?): NaraInlineReport.Comparison? {
        if (!report.keys.all { it in comparisonReportKeys }) return null
        val unit = report.nonNullString("unit")?.trim() ?: return null
        if (unit.isEmpty() || unit.length > MAX_UNIT_CHARS || hasHostileOrSecret(unit)) return null
        val barBpsArr = report["barBps"] as? JsonArray ?: return null
        val rawItems = report["items"] as? JsonArray ?: return null
        if (rawItems.size !in MIN_COMPARISON_ITEMS..MAX_COMPARISON_ITEMS) return null
        if (barBpsArr.size != rawItems.size) return null

        val barBpsList = mutableListOf<Int>()
        for (el in barBpsArr) {
            val bps = el.strictBarBps() ?: return null
            barBpsList.add(bps)
        }

        val labels = mutableSetOf<String>()
        val items = mutableListOf<NaraInlineReportComparisonItem>()
        rawItems.forEachIndexed { index, el ->
            val obj = el as? JsonObject ?: return null
            if (!obj.keys.all { it in comparisonItemKeys }) return null
            val label = obj.nonNullString("label")?.trim() ?: return null
            if (label.isEmpty() || label.length > MAX_LABEL_CHARS || !labels.add(label) || hasHostileOrSecret(label)) return null
            val value = obj.strictFiniteDouble("value") ?: return null
            if (value < 0.0 || value > MAX_VALUE_ABS) return null
            val itemBps = obj["barBps"]?.strictBarBps() ?: return null
            if (itemBps != barBpsList[index]) return null
            items.add(NaraInlineReportComparisonItem(label = label, value = value, barBps = itemBps))
        }
        return NaraInlineReport.Comparison(
            source = source,
            asOf = asOf,
            unit = unit,
            barBps = barBpsList.toImmutableList(),
            items = items.toImmutableList(),
        )
    }

    private fun parseProgress(report: JsonObject, source: String, asOf: String?): NaraInlineReport.Progress? {
        if (!report.keys.all { it in progressReportKeys }) return null
        val barBpsArr = report["barBps"] as? JsonArray ?: return null
        val rawItems = report["items"] as? JsonArray ?: return null
        if (rawItems.isEmpty() || rawItems.size > MAX_PROGRESS_ITEMS) return null
        if (barBpsArr.size != rawItems.size) return null

        val barBpsList = mutableListOf<Int>()
        for (el in barBpsArr) {
            val bps = el.strictBarBps() ?: return null
            barBpsList.add(bps)
        }

        val items = mutableListOf<NaraInlineReportProgressItem>()
        rawItems.forEachIndexed { index, el ->
            val obj = el as? JsonObject ?: return null
            if (!obj.keys.all { it in progressItemKeys }) return null
            val label = obj.nonNullString("label")?.trim() ?: return null
            if (label.isEmpty() || label.length > MAX_LABEL_CHARS || hasHostileOrSecret(label)) return null
            val current = obj.strictLong("current") ?: return null
            val total = obj.strictLong("total") ?: return null
            if (total !in 1L..MAX_PROGRESS_TOTAL || current !in 0L..total) return null
            val itemBps = obj["barBps"]?.strictBarBps() ?: return null
            if (itemBps != barBpsList[index]) return null
            val display = obj.nonNullString("display")?.trim() ?: return null
            if (display.isEmpty() || hasHostileOrSecret(display)) return null
            val isComplete = (obj["isComplete"] as? JsonPrimitive)?.takeUnless(JsonPrimitive::isString)?.booleanOrNull ?: return null
            if (isComplete != (current == total)) return null
            if (current < total && itemBps >= MAX_BAR_BPS) return null
            items.add(
                NaraInlineReportProgressItem(
                    label = label,
                    current = current,
                    total = total,
                    barBps = itemBps,
                    display = display,
                    isComplete = isComplete,
                ),
            )
        }
        return NaraInlineReport.Progress(
            source = source,
            asOf = asOf,
            barBps = barBpsList.toImmutableList(),
            items = items.toImmutableList(),
        )
    }

    private fun parseTable(
        report: JsonObject,
        block: JsonObject,
        source: String,
        asOf: String?,
    ): NaraInlineReport.Table? {
        if (!report.keys.all { it in commonReportKeys }) return null
        val fallback = parseFallbackTable(block)
        if (fallback.columns.isEmpty() || fallback.columns.size > MAX_TABLE_COLUMNS) return null
        if (fallback.columns.toSet().size != fallback.columns.size) return null
        if (fallback.rows.isEmpty() || fallback.rows.size > MAX_TABLE_ROWS) return null
        if (fallback.rows.any { it.size != fallback.columns.size }) return null
        if (fallback.rows.any { row -> row.any { it.length > MAX_CELL_CHARS || hasHostileOrSecret(it) } }) return null
        return NaraInlineReport.Table(source = source, asOf = asOf)
    }

    private fun isAuthorityTitle(text: String): Boolean {
        val lower = text.trim().lowercase(Locale.ROOT)
        return authorityTitleMarkers.any { lower.contains(it) }
    }

    private fun hasHostileOrSecret(text: String): Boolean =
        htmlOrUrlPattern.containsMatchIn(text) || secretPattern.containsMatchIn(text)

    private fun JsonObject.nonNullString(key: String): String? =
        (this[key] as? JsonPrimitive)?.takeIf(JsonPrimitive::isString)?.content

    private fun JsonObject.strictFiniteDouble(key: String): Double? {
        val prim = this[key] as? JsonPrimitive ?: return null
        if (prim.isString) return null
        val num = prim.doubleOrNull ?: return null
        return num.takeIf { it.isFinite() }
    }

    private fun JsonObject.strictLong(key: String): Long? {
        val prim = this[key] as? JsonPrimitive ?: return null
        if (prim.isString || prim.content.contains('.') || prim.content.contains('e', ignoreCase = true)) return null
        return prim.longOrNull
    }

    private fun JsonElement.strictBarBps(): Int? {
        val prim = this as? JsonPrimitive ?: return null
        if (prim.isString || prim.content.contains('.') || prim.content.contains('e', ignoreCase = true)) return null
        val raw = prim.longOrNull ?: return null
        return if (raw in 0L..MAX_BAR_BPS.toLong()) raw.toInt() else null
    }
}
