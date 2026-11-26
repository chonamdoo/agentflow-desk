package com.agentflow.mobile.core.model

/** Turns the server's per-file unified patch into display lines. Pure parsing, no verdicts. */
object UnifiedPatchParser {
    private val hunkHeader = Regex("""^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@""")

    fun parse(path: String, patch: String, additions: Int, deletions: Int): RunDiffFile {
        val lines = mutableListOf<RunDiffLine>()
        var oldLine = 0
        var newLine = 0
        var inHunk = false
        for (raw in patch.lines()) {
            val header = hunkHeader.find(raw)
            if (header != null) {
                oldLine = header.groupValues[1].toInt()
                newLine = header.groupValues[2].toInt()
                inHunk = true
                continue
            }
            if (!inHunk) continue
            when {
                raw.startsWith("+") -> {
                    lines += RunDiffLine(newLine, DiffLineKind.ADD, raw.substring(1))
                    newLine++
                }
                raw.startsWith("-") -> {
                    lines += RunDiffLine(oldLine, DiffLineKind.DELETE, raw.substring(1))
                    oldLine++
                }
                raw.startsWith("\\") -> Unit
                raw.isEmpty() && lines.isEmpty() -> Unit
                else -> {
                    lines += RunDiffLine(newLine, DiffLineKind.CONTEXT, if (raw.startsWith(" ")) raw.substring(1) else raw)
                    oldLine++
                    newLine++
                }
            }
        }
        while (lines.lastOrNull()?.let { it.kind == DiffLineKind.CONTEXT && it.content.isEmpty() } == true) {
            lines.removeAt(lines.lastIndex)
        }
        return RunDiffFile(path = path, additions = additions, deletions = deletions, lines = lines)
    }

    /** Split view rows: deletions on the left, additions on the right, context on both. */
    data class SplitRow(val left: RunDiffLine?, val right: RunDiffLine?)

    fun toSplitRows(lines: List<RunDiffLine>): List<SplitRow> {
        val rows = mutableListOf<SplitRow>()
        var index = 0
        while (index < lines.size) {
            val line = lines[index]
            when (line.kind) {
                DiffLineKind.CONTEXT -> {
                    rows += SplitRow(line, line)
                    index++
                }
                else -> {
                    val deletes = mutableListOf<RunDiffLine>()
                    val adds = mutableListOf<RunDiffLine>()
                    while (index < lines.size && lines[index].kind != DiffLineKind.CONTEXT) {
                        if (lines[index].kind == DiffLineKind.DELETE) deletes += lines[index] else adds += lines[index]
                        index++
                    }
                    for (row in 0 until maxOf(deletes.size, adds.size)) {
                        rows += SplitRow(deletes.getOrNull(row), adds.getOrNull(row))
                    }
                }
            }
        }
        return rows
    }
}
