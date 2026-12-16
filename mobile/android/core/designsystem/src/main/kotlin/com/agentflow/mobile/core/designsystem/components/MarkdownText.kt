package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

@Immutable
data class MarkdownInline(
    val text: String,
    val bold: Boolean = false,
    val code: Boolean = false,
    val mention: Boolean = false,
)

@Immutable
sealed interface MarkdownBlock {
    data class Paragraph(val inlines: List<MarkdownInline>) : MarkdownBlock
    data class Heading(val level: Int, val inlines: List<MarkdownInline>) : MarkdownBlock
    data class ListItem(
        val marker: String,
        val ordered: Boolean,
        val indentLevel: Int,
        val inlines: List<MarkdownInline>,
    ) : MarkdownBlock
    data class Table(
        val header: List<List<MarkdownInline>>,
        val rows: List<List<List<MarkdownInline>>>,
    ) : MarkdownBlock
    data class CodeBlock(val text: String) : MarkdownBlock
}

@Immutable
data class MarkdownTableField(
    val label: String,
    val value: List<MarkdownInline>,
)

object MarkdownParser {
    private val HEADING = Regex("^(#{1,3})[ \\t]+(.*)$")
    private val BULLET = Regex("^[-*][ \\t]+(.*)$")
    private val ORDERED = Regex("^(\\d+)([.)])[ \\t]+(.*)$")
    private val SEPARATOR_ROW = Regex("^[|:\\- ]+$")
    private const val FENCE = "```"

    fun parseBlocks(text: String, mentionRegex: Regex? = null): List<MarkdownBlock> {
        val lines = text.replace("\r\n", "\n").replace('\r', '\n').split('\n')
        val blocks = mutableListOf<MarkdownBlock>()
        val paragraph = mutableListOf<String>()

        fun flushParagraph() {
            if (paragraph.isEmpty()) return
            blocks += MarkdownBlock.Paragraph(parseInline(paragraph.joinToString("\n"), mentionRegex))
            paragraph.clear()
        }

        var index = 0
        while (index < lines.size) {
            val line = lines[index]
            val leading = line.trimStart()
            if (leading.startsWith(FENCE)) {
                flushParagraph()
                val closing = (index + 1 until lines.size).firstOrNull { lines[it].trimStart().startsWith(FENCE) }
                val end = closing ?: lines.size
                blocks += MarkdownBlock.CodeBlock(lines.subList(index + 1, end).joinToString("\n"))
                index = if (closing != null) closing + 1 else lines.size
                continue
            }
            if (leading.isBlank()) {
                flushParagraph()
                index += 1
                continue
            }
            if (leading.startsWith("|") && index + 1 < lines.size && isSeparatorRow(lines[index + 1])) {
                flushParagraph()
                var end = index + 2
                while (end < lines.size && lines[end].trimStart().startsWith("|")) end += 1
                blocks += MarkdownBlock.Table(
                    header = splitCells(line).map { parseInline(it, mentionRegex) },
                    rows = lines.subList(index + 2, end).map { row ->
                        splitCells(row).map { parseInline(it, mentionRegex) }
                    },
                )
                index = end
                continue
            }
            val heading = HEADING.matchEntire(leading)
            if (heading != null) {
                flushParagraph()
                blocks += MarkdownBlock.Heading(
                    level = heading.groupValues[1].length,
                    inlines = parseInline(heading.groupValues[2].trim(), mentionRegex),
                )
                index += 1
                continue
            }
            val indent = line.takeWhile { it == ' ' || it == '\t' }.length / 2
            val bullet = BULLET.matchEntire(leading)
            if (bullet != null) {
                flushParagraph()
                blocks += MarkdownBlock.ListItem(
                    marker = "•",
                    ordered = false,
                    indentLevel = indent,
                    inlines = parseInline(bullet.groupValues[1].trim(), mentionRegex),
                )
                index += 1
                continue
            }
            val ordered = ORDERED.matchEntire(leading)
            if (ordered != null) {
                flushParagraph()
                blocks += MarkdownBlock.ListItem(
                    marker = ordered.groupValues[1] + ordered.groupValues[2],
                    ordered = true,
                    indentLevel = indent,
                    inlines = parseInline(ordered.groupValues[3].trim(), mentionRegex),
                )
                index += 1
                continue
            }
            paragraph += line
            index += 1
        }
        flushParagraph()
        return blocks
    }

    fun parseInline(text: String, mentionRegex: Regex? = null): List<MarkdownInline> {
        val out = mutableListOf<MarkdownInline>()
        val plain = StringBuilder()

        fun flushPlain() {
            if (plain.isEmpty()) return
            appendWithMentions(out, plain.toString(), bold = false, mentionRegex = mentionRegex)
            plain.clear()
        }

        var i = 0
        while (i < text.length) {
            if (text[i] == '`') {
                val close = text.indexOf('`', i + 1)
                if (close > i + 1) {
                    flushPlain()
                    out += MarkdownInline(text.substring(i + 1, close), code = true)
                    i = close + 1
                    continue
                }
            }
            if (text.startsWith("**", i)) {
                val close = text.indexOf("**", i + 2)
                if (close > i + 2) {
                    flushPlain()
                    parseBoldContent(out, text.substring(i + 2, close), mentionRegex)
                    i = close + 2
                    continue
                }
            }
            plain.append(text[i])
            i += 1
        }
        flushPlain()
        return mergeAdjacent(out)
    }

    fun tableRowCards(table: MarkdownBlock.Table): List<List<MarkdownTableField>> {
        val labels = table.header.map { cell -> cell.joinToString("") { it.text }.trim() }
        val bodyRows = table.rows.ifEmpty { listOf(table.header) }
        val useHeaderLabels = table.rows.isNotEmpty()
        return bodyRows.map { cells ->
            cells.mapIndexed { column, value ->
                val label = labels.getOrNull(column)?.takeIf { useHeaderLabels && it.isNotEmpty() }
                MarkdownTableField(label = label ?: "${column + 1}", value = value)
            }
        }
    }

    internal fun splitCells(line: String): List<String> {
        val body = line.trim()
        val cells = mutableListOf<String>()
        val current = StringBuilder()
        var inCode = false
        var endedOnBoundary = false
        var i = 0
        while (i < body.length) {
            val ch = body[i]
            endedOnBoundary = false
            when {
                !inCode && ch == '\\' && i + 1 < body.length && body[i + 1] == '|' -> {
                    current.append('|')
                    i += 2
                    continue
                }
                ch == '`' -> {
                    if (inCode || body.indexOf('`', i + 1) > i) inCode = !inCode
                    current.append(ch)
                }
                ch == '|' && !inCode -> {
                    cells += current.toString()
                    current.clear()
                    endedOnBoundary = true
                }
                else -> current.append(ch)
            }
            i += 1
        }
        if (!endedOnBoundary) cells += current.toString()
        if (body.startsWith("|") && cells.isNotEmpty()) cells.removeAt(0)
        return cells.map { it.trim() }
    }

    private fun isSeparatorRow(line: String): Boolean {
        val trimmed = line.trim()
        return trimmed.contains('-') && SEPARATOR_ROW.matches(trimmed)
    }

    private fun parseBoldContent(out: MutableList<MarkdownInline>, inner: String, mentionRegex: Regex?) {
        val plain = StringBuilder()
        var i = 0
        while (i < inner.length) {
            if (inner[i] == '`') {
                val close = inner.indexOf('`', i + 1)
                if (close > i + 1) {
                    if (plain.isNotEmpty()) {
                        appendWithMentions(out, plain.toString(), bold = true, mentionRegex = mentionRegex)
                        plain.clear()
                    }
                    out += MarkdownInline(inner.substring(i + 1, close), bold = true, code = true)
                    i = close + 1
                    continue
                }
            }
            plain.append(inner[i])
            i += 1
        }
        if (plain.isNotEmpty()) {
            appendWithMentions(out, plain.toString(), bold = true, mentionRegex = mentionRegex)
        }
    }

    private fun appendWithMentions(
        out: MutableList<MarkdownInline>,
        text: String,
        bold: Boolean,
        mentionRegex: Regex?,
    ) {
        if (mentionRegex == null) {
            out += MarkdownInline(text, bold = bold)
            return
        }
        var cursor = 0
        for (match in mentionRegex.findAll(text)) {
            if (match.range.first > cursor) {
                out += MarkdownInline(text.substring(cursor, match.range.first), bold = bold)
            }
            out += MarkdownInline(match.value, bold = bold, mention = true)
            cursor = match.range.last + 1
        }
        if (cursor < text.length) {
            out += MarkdownInline(text.substring(cursor), bold = bold)
        }
    }

    private fun mergeAdjacent(items: List<MarkdownInline>): List<MarkdownInline> {
        val merged = mutableListOf<MarkdownInline>()
        for (item in items) {
            if (item.text.isEmpty()) continue
            val last = merged.lastOrNull()
            if (last != null && !last.mention && !item.mention && last.bold == item.bold && last.code == item.code) {
                merged[merged.lastIndex] = last.copy(text = last.text + item.text)
            } else {
                merged += item
            }
        }
        return merged
    }
}

internal fun botProseBlocks(text: String): List<MarkdownBlock> = MarkdownParser.parseBlocks(text)

@Composable
fun MarkdownText(
    text: String,
    modifier: Modifier = Modifier,
    style: TextStyle = MaterialTheme.typography.bodyMedium,
    color: Color = AgentFlowTokens.colors.fg,
    mentionRegex: Regex? = null,
) {
    val blocks = remember(text, mentionRegex) { MarkdownParser.parseBlocks(text, mentionRegex) }
    MarkdownBlocks(blocks = blocks, modifier = modifier, style = style, color = color)
}

@Composable
fun MarkdownBlocks(
    blocks: List<MarkdownBlock>,
    modifier: Modifier = Modifier,
    style: TextStyle = MaterialTheme.typography.bodyMedium,
    color: Color = AgentFlowTokens.colors.fg,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        blocks.forEach { block ->
            when (block) {
                is MarkdownBlock.Paragraph -> Text(
                    text = remember(block, tokens) { block.inlines.toAnnotatedString(tokens) },
                    style = style,
                    color = color,
                )
                is MarkdownBlock.Heading -> Text(
                    text = remember(block, tokens) { block.inlines.toAnnotatedString(tokens) },
                    style = style.copy(fontWeight = FontWeight.Bold),
                    color = color,
                )
                is MarkdownBlock.ListItem -> Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = AgentFlowSpacing.s3_5u * block.indentLevel),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    Text(
                        text = block.marker,
                        style = style,
                        color = tokens.fg3,
                        modifier = Modifier.widthIn(min = if (block.ordered) 18.dp else 10.dp),
                    )
                    Text(
                        text = remember(block, tokens) { block.inlines.toAnnotatedString(tokens) },
                        style = style,
                        color = color,
                        modifier = Modifier.weight(1f),
                    )
                }
                is MarkdownBlock.Table -> MarkdownTableCards(block, style, color, tokens)
                is MarkdownBlock.CodeBlock -> {
                    val shape = RoundedCornerShape(AgentFlowRadius.sm)
                    Text(
                        text = block.text,
                        style = style.copy(fontFamily = FontFamily.Monospace),
                        color = color,
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(tokens.s2, shape)
                            .border(AgentFlowBorder.hairline, tokens.line, shape)
                            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                    )
                }
            }
        }
    }
}

@Composable
private fun MarkdownTableCards(
    table: MarkdownBlock.Table,
    style: TextStyle,
    color: Color,
    tokens: AgentFlowColors,
) {
    val cards = remember(table, tokens) {
        MarkdownParser.tableRowCards(table).map { fields ->
            fields.map { field -> field.label to field.value.toAnnotatedString(tokens) }
        }
    }
    val shape = RoundedCornerShape(AgentFlowRadius.sm)
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        cards.forEach { fields ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s2, shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape)
                    .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                fields.forEach { (label, value) ->
                    Column {
                        Text(
                            text = label,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                        Text(
                            text = value,
                            style = style,
                            color = color,
                        )
                    }
                }
            }
        }
    }
}

private fun List<MarkdownInline>.toAnnotatedString(tokens: AgentFlowColors): AnnotatedString =
    buildAnnotatedString {
        this@toAnnotatedString.forEach { inline ->
            val span = SpanStyle(
                fontWeight = when {
                    inline.bold -> FontWeight.Bold
                    inline.mention -> FontWeight.SemiBold
                    else -> null
                },
                fontFamily = if (inline.code) FontFamily.Monospace else null,
                background = if (inline.code) tokens.s2 else Color.Unspecified,
                color = if (inline.mention) tokens.running else Color.Unspecified,
            )
            withStyle(span) { append(inline.text) }
        }
    }
