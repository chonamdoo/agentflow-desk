package com.agentflow.mobile.core.designsystem.components

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MarkdownParserTest {

    private val mention = Regex("@[^\\s@]+")

    @Test
    fun boldSpanIsParsedBetweenPlainText() {
        assertEquals(
            listOf(
                MarkdownInline("a "),
                MarkdownInline("굵게", bold = true),
                MarkdownInline(" b"),
            ),
            MarkdownParser.parseInline("a **굵게** b"),
        )
    }

    @Test
    fun inlineCodeIsMonospaceSegmentAndIgnoresMentions() {
        assertEquals(
            listOf(
                MarkdownInline("run "),
                MarkdownInline("./gradlew @task", code = true),
                MarkdownInline(" now"),
            ),
            MarkdownParser.parseInline("run `./gradlew @task` now", mention),
        )
    }

    @Test
    fun mentionIsHighlightedInsidePlainAndBoldText() {
        assertEquals(
            listOf(
                MarkdownInline("hi "),
                MarkdownInline("@bot-a", mention = true),
                MarkdownInline(" and "),
                MarkdownInline("@bot-b", bold = true, mention = true),
                MarkdownInline(" 확인", bold = true),
            ),
            MarkdownParser.parseInline("hi @bot-a and **@bot-b 확인**", mention),
        )
    }

    @Test
    fun mentionIsPlainWhenNoRegexProvided() {
        assertEquals(listOf(MarkdownInline("hi @bot-a")), MarkdownParser.parseInline("hi @bot-a"))
    }

    @Test
    fun unclosedBoldAndBacktickFallBackToLiteral() {
        assertEquals(listOf(MarkdownInline("a **b and `c")), MarkdownParser.parseInline("a **b and `c"))
        assertEquals(listOf(MarkdownInline("**** ``")), MarkdownParser.parseInline("**** ``"))
    }

    @Test
    fun bulletAndOrderedListsKeepMarkerAndIndent() {
        val blocks = MarkdownParser.parseBlocks("- one\n* two\n  - nested\n1. first\n2. **second**")
        assertEquals(
            listOf(
                MarkdownBlock.ListItem("•", ordered = false, indentLevel = 0, inlines = listOf(MarkdownInline("one"))),
                MarkdownBlock.ListItem("•", ordered = false, indentLevel = 0, inlines = listOf(MarkdownInline("two"))),
                MarkdownBlock.ListItem("•", ordered = false, indentLevel = 1, inlines = listOf(MarkdownInline("nested"))),
                MarkdownBlock.ListItem("1.", ordered = true, indentLevel = 0, inlines = listOf(MarkdownInline("first"))),
                MarkdownBlock.ListItem(
                    "2.",
                    ordered = true,
                    indentLevel = 0,
                    inlines = listOf(MarkdownInline("second", bold = true)),
                ),
            ),
            blocks,
        )
    }

    @Test
    fun boldAtLineStartIsNotTreatedAsBullet() {
        assertEquals(
            listOf(MarkdownBlock.Paragraph(listOf(MarkdownInline("굵게", bold = true), MarkdownInline(" 시작")))),
            MarkdownParser.parseBlocks("**굵게** 시작"),
        )
    }

    @Test
    fun headingsUpToThreeHashesAreParsedAndDeeperStayParagraph() {
        val blocks = MarkdownParser.parseBlocks("# 제목\n## 부제\n### 소제목\n#### 문단\n#태그")
        assertEquals(
            listOf(
                MarkdownBlock.Heading(1, listOf(MarkdownInline("제목"))),
                MarkdownBlock.Heading(2, listOf(MarkdownInline("부제"))),
                MarkdownBlock.Heading(3, listOf(MarkdownInline("소제목"))),
                MarkdownBlock.Paragraph(listOf(MarkdownInline("#### 문단\n#태그"))),
            ),
            blocks,
        )
    }

    @Test
    fun tableSkipsSeparatorRowAndUsesFirstRowAsHeader() {
        val blocks = MarkdownParser.parseBlocks("| 항목 | 상태 |\n|---|:---:|\n| 빌드 | **통과** |\n| 린트 |")
        assertEquals(
            listOf(
                MarkdownBlock.Table(
                    header = listOf(listOf(MarkdownInline("항목")), listOf(MarkdownInline("상태"))),
                    rows = listOf(
                        listOf(listOf(MarkdownInline("빌드")), listOf(MarkdownInline("통과", bold = true))),
                        listOf(listOf(MarkdownInline("린트"))),
                    ),
                ),
            ),
            blocks,
        )
    }

    @Test
    fun tableCellsSplitIgnoresPipesInsideCodeAndUnescapesEscapedPipe() {
        val blocks = MarkdownParser.parseBlocks("| 식 | 뜻 |\n| --- | --- |\n| `a | b` | x \\| y |")
        assertEquals(
            listOf(
                MarkdownBlock.Table(
                    header = listOf(listOf(MarkdownInline("식")), listOf(MarkdownInline("뜻"))),
                    rows = listOf(
                        listOf(listOf(MarkdownInline("a | b", code = true)), listOf(MarkdownInline("x | y"))),
                    ),
                ),
            ),
            blocks,
        )
    }

    @Test
    fun escapedPipeInsideCodeCellStaysLiteralAndUnclosedBacktickDoesNotOpenCode() {
        assertEquals(listOf("`a \\| b`", "c"), MarkdownParser.splitCells("| `a \\| b` | c |"))
        assertEquals(listOf("`x", "y"), MarkdownParser.splitCells("| `x | y |"))
    }

    @Test
    fun tabAfterHeadingAndListMarkersIsAccepted() {
        assertEquals(
            listOf(
                MarkdownBlock.Heading(1, listOf(MarkdownInline("Title"))),
                MarkdownBlock.ListItem("•", ordered = false, indentLevel = 0, inlines = listOf(MarkdownInline("item"))),
                MarkdownBlock.ListItem("3.", ordered = true, indentLevel = 1, inlines = listOf(MarkdownInline("step"))),
            ),
            MarkdownParser.parseBlocks("#\tTitle\n-\titem\n\t\t3.\tstep"),
        )
    }

    @Test
    fun tableWithoutSeparatorStaysParagraphEvenWhenLaterLinesLookLikeTable() {
        val text = "| a | b |\n| c | d |\n| e | f |"
        assertEquals(
            listOf(MarkdownBlock.Paragraph(listOf(MarkdownInline(text)))),
            MarkdownParser.parseBlocks(text),
        )
    }

    @Test
    fun tableRowCardsPairHeaderLabelsWithValuesAndFallBackToColumnIndex() {
        val table = MarkdownBlock.Table(
            header = listOf(listOf(MarkdownInline("이름")), emptyList()),
            rows = listOf(
                listOf(listOf(MarkdownInline("빌드")), listOf(MarkdownInline("통과", bold = true)), listOf(MarkdownInline("3s"))),
                listOf(listOf(MarkdownInline("린트"))),
            ),
        )
        assertEquals(
            listOf(
                listOf(
                    MarkdownTableField("이름", listOf(MarkdownInline("빌드"))),
                    MarkdownTableField("2", listOf(MarkdownInline("통과", bold = true))),
                    MarkdownTableField("3", listOf(MarkdownInline("3s"))),
                ),
                listOf(MarkdownTableField("이름", listOf(MarkdownInline("린트")))),
            ),
            MarkdownParser.tableRowCards(table),
        )
    }

    @Test
    fun tableRowCardsWithHeaderOnlyShowsHeaderCellsAsSingleCard() {
        val blocks = MarkdownParser.parseBlocks("| a | b |\n|---|---|")
        val table = blocks.single() as MarkdownBlock.Table
        assertEquals(
            listOf(
                listOf(
                    MarkdownTableField("1", listOf(MarkdownInline("a"))),
                    MarkdownTableField("2", listOf(MarkdownInline("b"))),
                ),
            ),
            MarkdownParser.tableRowCards(table),
        )
    }

    @Test
    fun unclosedFenceRunsToEndAsCode() {
        assertEquals(
            listOf(
                MarkdownBlock.Paragraph(listOf(MarkdownInline("intro"))),
                MarkdownBlock.CodeBlock("val x = 1\n- not list"),
            ),
            MarkdownParser.parseBlocks("intro\n```kotlin\nval x = 1\n- not list"),
        )
    }

    @Test
    fun indentedHeadingAndParenOrderedListAreRecognized() {
        assertEquals(
            listOf(
                MarkdownBlock.Heading(2, listOf(MarkdownInline("제목"))),
                MarkdownBlock.ListItem("1)", ordered = true, indentLevel = 0, inlines = listOf(MarkdownInline("첫째"))),
                MarkdownBlock.ListItem("2)", ordered = true, indentLevel = 2, inlines = listOf(MarkdownInline("둘째"))),
            ),
            MarkdownParser.parseBlocks("   ## 제목\n1) 첫째\n    2) 둘째"),
        )
    }

    @Test
    fun loneCarriageReturnsAreNormalizedToLineBreaks() {
        assertEquals(
            listOf(
                MarkdownBlock.Heading(1, listOf(MarkdownInline("t"))),
                MarkdownBlock.ListItem("•", ordered = false, indentLevel = 0, inlines = listOf(MarkdownInline("a"))),
                MarkdownBlock.Paragraph(listOf(MarkdownInline("b"))),
            ),
            MarkdownParser.parseBlocks("# t\r- a\r\n\rb"),
        )
    }

    @Test
    fun botProseBlocksRouteThroughMarkdownParser() {
        assertEquals(
            listOf(
                MarkdownBlock.Heading(3, listOf(MarkdownInline("요약"))),
                MarkdownBlock.ListItem(
                    "•",
                    ordered = false,
                    indentLevel = 0,
                    inlines = listOf(MarkdownInline("빌드", bold = true), MarkdownInline(" "), MarkdownInline("ok", code = true)),
                ),
            ),
            botProseBlocks("### 요약\n- **빌드** `ok`"),
        )
    }

    @Test
    fun malformedTableWithoutSeparatorFallsBackToLiteralParagraph() {
        val text = "| a | b |\n| c | d |"
        assertEquals(
            listOf(MarkdownBlock.Paragraph(listOf(MarkdownInline(text)))),
            MarkdownParser.parseBlocks(text),
        )
        assertEquals(
            listOf(MarkdownBlock.Paragraph(listOf(MarkdownInline("| only row |")))),
            MarkdownParser.parseBlocks("| only row |"),
        )
    }

    @Test
    fun blankLinesSeparateParagraphsAndSingleNewlinesAreKept() {
        assertEquals(
            listOf(
                MarkdownBlock.Paragraph(listOf(MarkdownInline("첫 줄\n둘째 줄"))),
                MarkdownBlock.Paragraph(listOf(MarkdownInline("다음 문단"))),
            ),
            MarkdownParser.parseBlocks("첫 줄\n둘째 줄\n\n\n다음 문단"),
        )
    }

    @Test
    fun fencedCodeIsKeptVerbatim() {
        val blocks = MarkdownParser.parseBlocks("```bash\n# comment\n- not a list\n```\nafter")
        assertEquals(
            listOf(
                MarkdownBlock.CodeBlock("# comment\n- not a list"),
                MarkdownBlock.Paragraph(listOf(MarkdownInline("after"))),
            ),
            blocks,
        )
    }

    @Test
    fun plainTextWithoutMarkdownIsSingleParagraph() {
        val blocks = MarkdownParser.parseBlocks("그냥 문장입니다.")
        assertEquals(1, blocks.size)
        assertTrue(blocks.single() is MarkdownBlock.Paragraph)
    }
}
