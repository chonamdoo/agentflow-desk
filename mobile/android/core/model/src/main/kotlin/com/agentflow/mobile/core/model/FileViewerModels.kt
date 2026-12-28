package com.agentflow.mobile.core.model

import kotlinx.serialization.KSerializer
import kotlinx.serialization.Serializable
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.Json

@Serializable(with = ViewerKindSerializer::class)
enum class ViewerKind(val wireName: String) {
    IMAGE("image"),
    SVG("svg"),
    MARKDOWN("markdown"),
    HTML("html"),
    CODE("code"),
    JSON("json"),
    CSV("csv"),
    PDF("pdf"),
    AUDIO("audio"),
    VIDEO("video"),
    BINARY("binary"),
    EXECUTABLE("executable"),
    UNKNOWN("unknown"),
    ;

    val isMediaGalleryEligible: Boolean
        get() = this == IMAGE || this == SVG || this == VIDEO

    companion object {
        fun fromWire(value: String): ViewerKind =
            entries.firstOrNull { it.wireName.equals(value.trim(), ignoreCase = true) } ?: UNKNOWN
    }
}

object ViewerKindSerializer : KSerializer<ViewerKind> {
    override val descriptor: SerialDescriptor =
        PrimitiveSerialDescriptor("ViewerKind", PrimitiveKind.STRING)

    override fun serialize(encoder: Encoder, value: ViewerKind) {
        encoder.encodeString(value.wireName)
    }

    override fun deserialize(decoder: Decoder): ViewerKind =
        ViewerKind.fromWire(decoder.decodeString())
}

@Serializable
data class FileMetaResponse(
    val exists: Boolean,
    val path: String,
    val name: String,
    val sizeBytes: Long,
    val etag: String,
    val viewerKind: ViewerKind,
    val mimeType: String,
    val isExecutable: Boolean,
    val previewable: Boolean,
    val maxPreviewBytes: Long,
) {
    val isExecutableFile: Boolean
        get() = isExecutable || viewerKind == ViewerKind.EXECUTABLE
}

@Serializable
data class GalleryItem(
    val index: Int,
    val path: String,
    val name: String,
    val sizeBytes: Long,
    val etag: String,
    val viewerKind: ViewerKind,
    val mimeType: String,
    val isExecutable: Boolean,
    val previewable: Boolean,
    val maxPreviewBytes: Long,
) {
    val isExecutableFile: Boolean
        get() = isExecutable || viewerKind == ViewerKind.EXECUTABLE
}

@Serializable
data class GalleryResponse(
    val dir: String,
    val items: List<GalleryItem> = emptyList(),
    val truncated: Boolean = false,
)

object FileViewerJsonCodec {
    val json: Json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
        explicitNulls = false
    }

    fun decodeMeta(raw: String): Result<FileMetaResponse> =
        runCatching { json.decodeFromString(FileMetaResponse.serializer(), raw) }

    fun decodeGallery(raw: String): Result<GalleryResponse> =
        runCatching { json.decodeFromString(GalleryResponse.serializer(), raw) }
}

object FileViewerLimits {
    const val MAX_TEXT_PREVIEW_BYTES: Long = 1024L * 1024L
    const val MAX_SVG_PREVIEW_BYTES: Long = 2L * 1024L * 1024L
    const val MAX_IMAGE_PREVIEW_BYTES: Long = 20L * 1024L * 1024L
    const val MAX_PDF_PREVIEW_BYTES: Long = 64L * 1024L * 1024L
    const val MAX_MEDIA_PREVIEW_BYTES: Long = 256L * 1024L * 1024L
    const val MAX_JSON_DEPTH: Int = 64
    const val MAX_JSON_NODES: Int = 100_000
    const val MAX_CSV_ROWS: Int = 10_000
    const val MAX_CSV_COLS: Int = 200
    const val MAX_CSV_CELLS: Int = 100_000
    const val MAX_PDF_EDGE_PX: Int = 2048
    const val STALE_TEMP_TTL_MS: Long = 10L * 60L * 1000L
    const val MIN_ZOOM: Float = 1f
    const val MAX_ZOOM: Float = 8f
    const val DOUBLE_TAP_ZOOM: Float = 2f
    const val SWIPE_WIDTH_FRACTION: Float = 0.2f
    const val SWIPE_HORIZONTAL_RATIO: Float = 1.5f
}

data class CsvTable(
    val headers: List<String>,
    val rows: List<List<String>>,
    val totalColumns: Int,
)

sealed interface CsvParseResult {
    data class Parsed(val table: CsvTable) : CsvParseResult
    data class LimitExceeded(val reason: String) : CsvParseResult
}

object CsvRfc4180Parser {
    fun delimiterForMimeType(mimeType: String?): Char {
        val base = mimeType.orEmpty().substringBefore(';').trim().lowercase()
        return if (base == "text/tab-separated-values") '\t' else ','
    }

    fun parse(
        raw: String,
        maxRows: Int = FileViewerLimits.MAX_CSV_ROWS,
        maxCols: Int = FileViewerLimits.MAX_CSV_COLS,
        maxCells: Int = FileViewerLimits.MAX_CSV_CELLS,
        delimiter: Char = ',',
    ): CsvParseResult {
        val text = if (raw.startsWith('\uFEFF')) raw.substring(1) else raw
        if (text.isEmpty()) {
            return CsvParseResult.Parsed(CsvTable(emptyList(), emptyList(), 0))
        }
        val rows = mutableListOf<List<String>>()
        var currentRow = mutableListOf<String>()
        val field = StringBuilder()
        var inQuotes = false
        var sawFieldContent = false
        var maxObservedCols = 0
        var cellCount = 0
        var i = 0

        fun finishCell(): CsvParseResult.LimitExceeded? {
            currentRow.add(field.toString())
            field.setLength(0)
            sawFieldContent = false
            cellCount += 1
            if (currentRow.size > maxCols) {
                return CsvParseResult.LimitExceeded("열 개수가 제한(${maxCols})을 넘었어요.")
            }
            if (cellCount > maxCells) {
                return CsvParseResult.LimitExceeded("셀 개수가 제한(${maxCells})을 넘었어요.")
            }
            return null
        }

        fun finishRow(): CsvParseResult.LimitExceeded? {
            val exceeded = finishCell()
            if (exceeded != null) return exceeded
            if (currentRow.size > maxObservedCols) maxObservedCols = currentRow.size
            rows.add(currentRow)
            if (rows.size > maxRows) {
                return CsvParseResult.LimitExceeded("행 개수가 제한(${maxRows})을 넘었어요.")
            }
            currentRow = mutableListOf()
            return null
        }

        while (i < text.length) {
            val ch = text[i]
            if (inQuotes) {
                if (ch == '"') {
                    if (i + 1 < text.length && text[i + 1] == '"') {
                        field.append('"')
                        i += 2
                    } else {
                        inQuotes = false
                        i += 1
                    }
                } else {
                    field.append(ch)
                    i += 1
                }
            } else {
                when (ch) {
                    '"' -> {
                        if (field.isEmpty()) {
                            inQuotes = true
                            sawFieldContent = true
                        } else {
                            field.append(ch)
                            sawFieldContent = true
                        }
                        i += 1
                    }
                    delimiter -> {
                        val exceeded = finishCell()
                        if (exceeded != null) return exceeded
                        i += 1
                    }
                    '\r' -> {
                        val exceeded = finishRow()
                        if (exceeded != null) return exceeded
                        i += if (i + 1 < text.length && text[i + 1] == '\n') 2 else 1
                    }
                    '\n' -> {
                        val exceeded = finishRow()
                        if (exceeded != null) return exceeded
                        i += 1
                    }
                    else -> {
                        field.append(ch)
                        sawFieldContent = true
                        i += 1
                    }
                }
            }
        }

        if (sawFieldContent || currentRow.isNotEmpty()) {
            val exceeded = finishRow()
            if (exceeded != null) return exceeded
        }

        if (rows.isEmpty()) {
            return CsvParseResult.Parsed(CsvTable(emptyList(), emptyList(), 0))
        }
        val headers = rows.first()
        val dataRows = if (rows.size > 1) rows.subList(1, rows.size).toList() else emptyList()
        return CsvParseResult.Parsed(
            CsvTable(
                headers = headers,
                rows = dataRows,
                totalColumns = maxObservedCols,
            ),
        )
    }
}

sealed interface BoundedJsonNode {
    data class ObjectNode(val entries: List<Pair<String, BoundedJsonNode>>) : BoundedJsonNode
    data class ArrayNode(val items: List<BoundedJsonNode>) : BoundedJsonNode
    data class StringNode(val value: String) : BoundedJsonNode
    data class NumberNode(val rawText: String) : BoundedJsonNode
    data class BooleanNode(val value: Boolean) : BoundedJsonNode
    data object NullNode : BoundedJsonNode
}

data class JsonTableProjection(
    val columns: List<String>,
    val rows: List<Map<String, String>>,
)

sealed interface BoundedJsonParseResult {
    data class Parsed(
        val root: BoundedJsonNode,
        val nodeCount: Int,
        val maxDepth: Int,
        val tableProjection: JsonTableProjection? = null,
    ) : BoundedJsonParseResult

    data class LimitExceeded(val reason: String) : BoundedJsonParseResult
    data class Invalid(val message: String) : BoundedJsonParseResult
}

object BoundedJsonParser {
    fun parse(
        raw: String,
        maxDepth: Int = FileViewerLimits.MAX_JSON_DEPTH,
        maxNodes: Int = FileViewerLimits.MAX_JSON_NODES,
    ): BoundedJsonParseResult {
        val text = if (raw.startsWith('\uFEFF')) raw.substring(1) else raw
        val cursor = JsonCursor(text, maxDepth, maxNodes)
        val root = try {
            cursor.skipWhitespace()
            val value = cursor.parseValue(depth = 1)
            cursor.skipWhitespace()
            if (!cursor.isEof()) {
                return BoundedJsonParseResult.Invalid("JSON 뒤에 예상하지 못한 문자가 있어요.")
            }
            value
        } catch (e: JsonLimitAbort) {
            return BoundedJsonParseResult.LimitExceeded(e.message ?: "JSON 크기 제한을 넘었어요.")
        } catch (e: JsonSyntaxAbort) {
            return BoundedJsonParseResult.Invalid(e.message ?: "JSON 형식이 올바르지 않아요.")
        }
        val projection = projectTopLevelTable(root)
        return BoundedJsonParseResult.Parsed(
            root = root,
            nodeCount = cursor.nodeCount,
            maxDepth = cursor.maxObservedDepth,
            tableProjection = projection,
        )
    }

    private fun projectTopLevelTable(root: BoundedJsonNode): JsonTableProjection? {
        if (root !is BoundedJsonNode.ArrayNode || root.items.isEmpty()) return null
        if (root.items.any { it !is BoundedJsonNode.ObjectNode }) return null
        val columns = LinkedHashSet<String>()
        val rows = mutableListOf<Map<String, String>>()
        for (item in root.items) {
            val obj = item as BoundedJsonNode.ObjectNode
            val row = LinkedHashMap<String, String>()
            for ((key, value) in obj.entries) {
                if (columns.size < FileViewerLimits.MAX_CSV_COLS || key in columns) {
                    columns.add(key)
                }
                row[key] = formatLeafOrSummary(value)
            }
            rows.add(row)
            if (columns.size.toLong() * rows.size.toLong() > FileViewerLimits.MAX_CSV_CELLS.toLong()) {
                return null
            }
        }
        if (columns.isEmpty()) return null
        return JsonTableProjection(columns = columns.toList(), rows = rows)
    }

    fun formatLeafOrSummary(node: BoundedJsonNode): String = when (node) {
        is BoundedJsonNode.StringNode -> node.value
        is BoundedJsonNode.NumberNode -> node.rawText
        is BoundedJsonNode.BooleanNode -> node.value.toString()
        BoundedJsonNode.NullNode -> "null"
        is BoundedJsonNode.ArrayNode -> "[${node.items.size}]"
        is BoundedJsonNode.ObjectNode -> "{${node.entries.size}}"
    }

    private class JsonLimitAbort(message: String) : Exception(message)
    private class JsonSyntaxAbort(message: String) : Exception(message)

    private class JsonCursor(
        private val input: String,
        private val maxDepth: Int,
        private val maxNodes: Int,
    ) {
        private var pos: Int = 0
        var nodeCount: Int = 0
            private set
        var maxObservedDepth: Int = 0
            private set

        fun isEof(): Boolean = pos >= input.length

        fun skipWhitespace() {
            while (pos < input.length) {
                val ch = input[pos]
                if (ch == ' ' || ch == '\t' || ch == '\r' || ch == '\n') {
                    pos += 1
                } else {
                    break
                }
            }
        }

        private fun bumpNode(depth: Int) {
            nodeCount += 1
            if (depth > maxObservedDepth) maxObservedDepth = depth
            if (depth > maxDepth) {
                throw JsonLimitAbort("JSON 중첩 깊이가 제한(${maxDepth})을 넘었어요.")
            }
            if (nodeCount > maxNodes) {
                throw JsonLimitAbort("JSON 항목 수가 제한(${maxNodes})을 넘었어요.")
            }
        }

        fun parseValue(depth: Int): BoundedJsonNode {
            skipWhitespace()
            if (isEof()) throw JsonSyntaxAbort("JSON 값이 비어 있어요.")
            bumpNode(depth)
            return when (input[pos]) {
                '{' -> parseObject(depth)
                '[' -> parseArray(depth)
                '"' -> BoundedJsonNode.StringNode(parseString())
                't' -> parseLiteral("true", BoundedJsonNode.BooleanNode(true))
                'f' -> parseLiteral("false", BoundedJsonNode.BooleanNode(false))
                'n' -> parseLiteral("null", BoundedJsonNode.NullNode)
                '-', in '0'..'9' -> BoundedJsonNode.NumberNode(parseNumberRaw())
                else -> throw JsonSyntaxAbort("알 수 없는 JSON 문자 '${input[pos]}'가 있어요.")
            }
        }

        private fun parseObject(depth: Int): BoundedJsonNode.ObjectNode {
            pos += 1
            skipWhitespace()
            val entries = mutableListOf<Pair<String, BoundedJsonNode>>()
            if (pos < input.length && input[pos] == '}') {
                pos += 1
                return BoundedJsonNode.ObjectNode(entries)
            }
            while (true) {
                skipWhitespace()
                if (pos >= input.length || input[pos] != '"') {
                    throw JsonSyntaxAbort("객체 키 문자열이 필요해요.")
                }
                val key = parseString()
                skipWhitespace()
                if (pos >= input.length || input[pos] != ':') {
                    throw JsonSyntaxAbort("객체 키 뒤에 ':'가 필요해요.")
                }
                pos += 1
                val value = parseValue(depth + 1)
                entries.add(key to value)
                skipWhitespace()
                if (pos >= input.length) throw JsonSyntaxAbort("닫히지 않은 JSON 객체예요.")
                when (input[pos]) {
                    ',' -> pos += 1
                    '}' -> {
                        pos += 1
                        return BoundedJsonNode.ObjectNode(entries)
                    }
                    else -> throw JsonSyntaxAbort("JSON 객체 구분자가 잘못됐어요.")
                }
            }
        }

        private fun parseArray(depth: Int): BoundedJsonNode.ArrayNode {
            pos += 1
            skipWhitespace()
            val items = mutableListOf<BoundedJsonNode>()
            if (pos < input.length && input[pos] == ']') {
                pos += 1
                return BoundedJsonNode.ArrayNode(items)
            }
            while (true) {
                val value = parseValue(depth + 1)
                items.add(value)
                skipWhitespace()
                if (pos >= input.length) throw JsonSyntaxAbort("닫히지 않은 JSON 배열이에요.")
                when (input[pos]) {
                    ',' -> pos += 1
                    ']' -> {
                        pos += 1
                        return BoundedJsonNode.ArrayNode(items)
                    }
                    else -> throw JsonSyntaxAbort("JSON 배열 구분자가 잘못됐어요.")
                }
            }
        }

        private fun parseString(): String {
            pos += 1
            val out = StringBuilder()
            while (pos < input.length) {
                val ch = input[pos]
                if (ch == '"') {
                    pos += 1
                    return out.toString()
                }
                if (ch == '\\') {
                    pos += 1
                    if (pos >= input.length) throw JsonSyntaxAbort("닫히지 않은 이스케이프예요.")
                    when (val esc = input[pos]) {
                        '"', '\\', '/' -> out.append(esc)
                        'b' -> out.append('\b')
                        'f' -> out.append('\u000C')
                        'n' -> out.append('\n')
                        'r' -> out.append('\r')
                        't' -> out.append('\t')
                        'u' -> {
                            if (pos + 4 >= input.length) throw JsonSyntaxAbort("잘못된 유니코드 이스케이프예요.")
                            val hex = input.substring(pos + 1, pos + 5)
                            val code = hex.toIntOrNull(16)
                                ?: throw JsonSyntaxAbort("잘못된 유니코드 이스케이프예요.")
                            out.append(code.toChar())
                            pos += 4
                        }
                        else -> throw JsonSyntaxAbort("지원하지 않는 이스케이프 '\\$esc'예요.")
                    }
                    pos += 1
                } else if (ch.code < 0x20) {
                    throw JsonSyntaxAbort("문자열 안의 제어 문자가 있어요.")
                } else {
                    out.append(ch)
                    pos += 1
                }
            }
            throw JsonSyntaxAbort("닫히지 않은 JSON 문자열이에요.")
        }

        private fun parseLiteral(literal: String, node: BoundedJsonNode): BoundedJsonNode {
            if (!input.startsWith(literal, startIndex = pos)) {
                throw JsonSyntaxAbort("예상한 리터럴 '$literal'이 아니에요.")
            }
            pos += literal.length
            return node
        }

        private fun parseNumberRaw(): String {
            val start = pos
            if (input[pos] == '-') pos += 1
            if (pos >= input.length || input[pos] !in '0'..'9') {
                throw JsonSyntaxAbort("잘못된 JSON 숫자예요.")
            }
            if (input[pos] == '0') {
                pos += 1
            } else {
                while (pos < input.length && input[pos] in '0'..'9') pos += 1
            }
            if (pos < input.length && input[pos] == '.') {
                pos += 1
                if (pos >= input.length || input[pos] !in '0'..'9') {
                    throw JsonSyntaxAbort("소수점 뒤 숫자가 필요해요.")
                }
                while (pos < input.length && input[pos] in '0'..'9') pos += 1
            }
            if (pos < input.length && (input[pos] == 'e' || input[pos] == 'E')) {
                pos += 1
                if (pos < input.length && (input[pos] == '+' || input[pos] == '-')) pos += 1
                if (pos >= input.length || input[pos] !in '0'..'9') {
                    throw JsonSyntaxAbort("지수 숫자가 필요해요.")
                }
                while (pos < input.length && input[pos] in '0'..'9') pos += 1
            }
            return input.substring(start, pos)
        }
    }
}

fun middleTruncateFilename(name: String, maxChars: Int = 28): String {
    val safe = name.trim()
    if (maxChars <= 0) return ""
    if (safe.length <= maxChars) return safe
    val ellipsis = "…"
    if (maxChars <= 3) return safe.take(maxChars)
    val dotIndex = safe.lastIndexOf('.')
    val hasExtension = dotIndex > 0 && dotIndex < safe.length - 1
    if (hasExtension) {
        val ext = safe.substring(dotIndex)
        val stem = safe.substring(0, dotIndex)
        val availableForStem = maxChars - ext.length - ellipsis.length
        if (availableForStem >= 4) {
            val headLen = (availableForStem + 1) / 2
            val tailLen = availableForStem - headLen
            val stemTail = if (tailLen > 0) stem.takeLast(tailLen) else ""
            return stem.take(headLen) + ellipsis + stemTail + ext
        }
        val minKeep = maxChars - ellipsis.length - 1
        if (minKeep >= 1 && ext.length < maxChars - 2) {
            return safe.take(maxChars - ext.length - ellipsis.length) + ellipsis + ext
        }
    }
    val remaining = maxChars - ellipsis.length
    val head = (remaining + 1) / 2
    val tail = remaining - head
    return safe.take(head) + ellipsis + if (tail > 0) safe.takeLast(tail) else ""
}

object GalleryNavigation {
    fun canNavigate(count: Int): Boolean = count > 1

    fun clampIndex(index: Int, count: Int): Int {
        if (count <= 0) return 0
        return index.coerceIn(0, count - 1)
    }

    fun nextIndex(index: Int, count: Int): Int {
        if (count <= 0) return 0
        val current = clampIndex(index, count)
        return (current + 1).coerceAtMost(count - 1)
    }

    fun prevIndex(index: Int, count: Int): Int {
        if (count <= 0) return 0
        val current = clampIndex(index, count)
        return (current - 1).coerceAtLeast(0)
    }

    fun clampZoom(zoom: Float): Float =
        if (zoom.isNaN()) FileViewerLimits.MIN_ZOOM
        else zoom.coerceIn(FileViewerLimits.MIN_ZOOM, FileViewerLimits.MAX_ZOOM)

    fun isPagerScrollEnabled(zoom: Float): Boolean =
        clampZoom(zoom) <= FileViewerLimits.MIN_ZOOM

    fun shouldSwipePage(dx: Float, dy: Float, widthPx: Float, zoom: Float): Boolean {
        if (!isPagerScrollEnabled(zoom) || widthPx <= 0f) return false
        val absX = kotlin.math.abs(dx)
        val absY = kotlin.math.abs(dy)
        return absX >= widthPx * FileViewerLimits.SWIPE_WIDTH_FRACTION &&
            absX >= absY * FileViewerLimits.SWIPE_HORIZONTAL_RATIO
    }

    fun formatCounter(index: Int, count: Int): String {
        if (count <= 0) return "(0/0)"
        return "(${clampIndex(index, count) + 1}/$count)"
    }
}

enum class FileViewerLayoutMode {
    LIST,
    GRID,
}

enum class FileViewerContentMode {
    PREVIEW,
    SOURCE,
}

data class FileViewerRequestKey(
    val viewerId: String,
    val generation: Long,
    val path: String,
    val etag: String?,
)

data class ExecutableApprovalKey(
    val path: String,
    val etag: String,
)

sealed interface FileViewerContent {
    data object None : FileViewerContent
    data class TextPayload(
        val text: String,
        val sanitizedPreview: String? = null,
        val isSanitizedHtml: Boolean = false,
    ) : FileViewerContent

    data class BinaryBytes(
        val bytes: ByteArray,
        val mimeType: String,
        val isSanitizedSvg: Boolean = false,
    ) : FileViewerContent {
        override fun equals(other: Any?): Boolean {
            if (this === other) return true
            if (other !is BinaryBytes) return false
            return mimeType == other.mimeType &&
                isSanitizedSvg == other.isSanitizedSvg &&
                bytes.contentEquals(other.bytes)
        }

        override fun hashCode(): Int {
            var result = bytes.contentHashCode()
            result = 31 * result + mimeType.hashCode()
            result = 31 * result + isSanitizedSvg.hashCode()
            return result
        }
    }

    data class LocalFilePayload(
        val absolutePath: String,
        val mimeType: String,
        val sizeBytes: Long,
    ) : FileViewerContent
}

sealed interface FileViewerPhase {
    data object Idle : FileViewerPhase
    data object Loading : FileViewerPhase
    data object Ready : FileViewerPhase
    data class ExecutableWarning(val key: ExecutableApprovalKey) : FileViewerPhase
    data class Forbidden(val message: String = "이 파일을 볼 권한이 없어요.") : FileViewerPhase
    data class ReloadRequired(val message: String = "파일이 바뀌었어요. 다시 열어 주세요.") : FileViewerPhase
    data class TooLarge(val message: String = "미리보기 크기를 넘었어요.") : FileViewerPhase
    data class Unsupported(val message: String = "이 형식은 미리 볼 수 없어요.") : FileViewerPhase
    data class Failed(val message: String) : FileViewerPhase
}

data class FileViewerState(
    val viewerId: String = "default",
    val activeGeneration: Long = 0L,
    val activePath: String? = null,
    val activeEtag: String? = null,
    val meta: FileMetaResponse? = null,
    val phase: FileViewerPhase = FileViewerPhase.Idle,
    val content: FileViewerContent = FileViewerContent.None,
    val gallery: GalleryResponse? = null,
    val layoutMode: FileViewerLayoutMode = FileViewerLayoutMode.LIST,
    val contentMode: FileViewerContentMode = FileViewerContentMode.PREVIEW,
    val approvedExecutables: Set<ExecutableApprovalKey> = emptySet(),
    val canShare: Boolean = true,
)

object FileViewerStateReducer {
    fun beginSelection(state: FileViewerState, path: String): Pair<FileViewerState, FileViewerRequestKey> {
        val nextGeneration = state.activeGeneration + 1L
        val key = FileViewerRequestKey(
            viewerId = state.viewerId,
            generation = nextGeneration,
            path = path,
            etag = null,
        )
        val nextState = state.copy(
            activeGeneration = nextGeneration,
            activePath = path,
            activeEtag = null,
            meta = null,
            phase = FileViewerPhase.Loading,
            content = FileViewerContent.None,
            contentMode = FileViewerContentMode.PREVIEW,
        )
        return nextState to key
    }

    fun isCurrent(state: FileViewerState, key: FileViewerRequestKey): Boolean =
        state.viewerId == key.viewerId &&
            state.activeGeneration == key.generation &&
            state.activePath == key.path &&
            (key.etag == null || (state.activeEtag != null && state.activeEtag == key.etag))

    fun applyMeta(
        state: FileViewerState,
        key: FileViewerRequestKey,
        meta: FileMetaResponse,
    ): FileViewerState {
        if (!isCurrent(state, key)) return state
        val approvalKey = ExecutableApprovalKey(meta.path, meta.etag)
        if (meta.isExecutableFile && approvalKey !in state.approvedExecutables) {
            return state.copy(
                activeEtag = meta.etag,
                meta = meta,
                phase = FileViewerPhase.ExecutableWarning(approvalKey),
                content = FileViewerContent.None,
            )
        }
        return state.copy(
            activeEtag = meta.etag,
            meta = meta,
            phase = FileViewerPhase.Loading,
        )
    }

    fun approveExecutable(state: FileViewerState, key: ExecutableApprovalKey): FileViewerState {
        val currentMeta = state.meta ?: return state
        if (currentMeta.path != key.path || currentMeta.etag != key.etag) return state
        return state.copy(
            approvedExecutables = state.approvedExecutables + key,
            phase = FileViewerPhase.Loading,
        )
    }

    fun applyContent(
        state: FileViewerState,
        key: FileViewerRequestKey,
        content: FileViewerContent,
    ): FileViewerState {
        if (!isCurrent(state, key)) return state
        val meta = state.meta
        if (meta != null && meta.isExecutableFile) {
            val approvalKey = ExecutableApprovalKey(meta.path, meta.etag)
            if (approvalKey !in state.approvedExecutables) {
                return state.copy(
                    phase = FileViewerPhase.ExecutableWarning(approvalKey),
                    content = FileViewerContent.None,
                )
            }
        }
        return state.copy(
            phase = FileViewerPhase.Ready,
            content = content,
        )
    }

    fun applyGallery(
        state: FileViewerState,
        gallery: GalleryResponse,
        capturedGalleryGeneration: Long,
        currentGalleryGeneration: Long,
    ): FileViewerState {
        if (capturedGalleryGeneration != currentGalleryGeneration) return state
        if (state.phase is FileViewerPhase.Forbidden) return state
        return state.copy(gallery = gallery)
    }

    fun applyForbidden(state: FileViewerState, key: FileViewerRequestKey): FileViewerState {
        if (!isCurrent(state, key)) return state
        return state.copy(
            activeGeneration = state.activeGeneration + 1L,
            activePath = null,
            activeEtag = null,
            meta = null,
            gallery = null,
            phase = FileViewerPhase.Forbidden(),
            content = FileViewerContent.None,
            approvedExecutables = emptySet(),
        )
    }

    fun applyGalleryForbidden(state: FileViewerState): FileViewerState = state.copy(
        activeGeneration = state.activeGeneration + 1L,
        activePath = null,
        activeEtag = null,
        meta = null,
        gallery = null,
        phase = FileViewerPhase.Forbidden(),
        content = FileViewerContent.None,
        approvedExecutables = emptySet(),
    )

    fun applyConflictOrMismatch(
        state: FileViewerState,
        key: FileViewerRequestKey,
        message: String = "파일이 바뀌었어요. 다시 열어 주세요.",
    ): FileViewerState {
        if (!isCurrent(state, key)) return state
        return state.copy(
            phase = FileViewerPhase.ReloadRequired(message),
            content = FileViewerContent.None,
        )
    }

    fun applyTooLarge(state: FileViewerState, key: FileViewerRequestKey): FileViewerState {
        if (!isCurrent(state, key)) return state
        return state.copy(
            phase = FileViewerPhase.TooLarge(),
            content = FileViewerContent.None,
        )
    }

    fun applyUnsupported(state: FileViewerState, key: FileViewerRequestKey): FileViewerState {
        if (!isCurrent(state, key)) return state
        return state.copy(
            phase = FileViewerPhase.Unsupported(),
            content = FileViewerContent.None,
        )
    }

    fun applyFailure(
        state: FileViewerState,
        key: FileViewerRequestKey,
        message: String,
    ): FileViewerState {
        if (!isCurrent(state, key)) return state
        return state.copy(
            phase = FileViewerPhase.Failed(message),
            content = FileViewerContent.None,
        )
    }

    fun wipeOnClose(state: FileViewerState): FileViewerState = state.copy(
        activeGeneration = state.activeGeneration + 1L,
        activePath = null,
        activeEtag = null,
        meta = null,
        gallery = null,
        phase = FileViewerPhase.Idle,
        content = FileViewerContent.None,
        approvedExecutables = emptySet(),
    )
}
