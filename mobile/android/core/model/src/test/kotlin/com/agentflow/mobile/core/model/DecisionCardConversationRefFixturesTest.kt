package com.agentflow.mobile.core.model

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DecisionCardConversationRefFixturesTest {

    private val json = Json { ignoreUnknownKeys = true }

    private fun loadFixture(name: String): JsonObject {
        var dir: File? = File(System.getProperty("user.dir")).canonicalFile
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/decision-cards/conversation-ref/$name")
            if (candidate.isFile) return json.parseToJsonElement(candidate.readText()).jsonObject
            dir = dir.parentFile
        }
        error("Could not locate conversation-ref fixture $name from ${System.getProperty("user.dir")}")
    }

    private fun parseSingle(evidence: JsonObject): DecisionEvidenceItem =
        DecisionEvidenceJsonParser.parseEvidenceItems(JsonArray(listOf(evidence))).single()

    @Test
    fun stored03ChipsValidityAndTombstone() {
        val fx = loadFixture("03-stored-evidence-chips.json")
        val cases = fx["cases"]!!.jsonArray
        assertTrue(cases.size >= 11)
        for (elem in cases) {
            val case = elem.jsonObject
            val id = case["id"]!!.jsonPrimitive.content
            val expected = case["expected"]!!.jsonObject
            val item = parseSingle(case["evidence"]!!.jsonObject)
            val valid = DecisionEvidenceSanitizer.isValidStoredEvidenceItem(item)
            assertEquals("valid $id", expected["valid"]!!.jsonPrimitive.boolean, valid)
            if (!valid) continue
            val chip = expected["chip"]!!.jsonObject
            assertEquals("label $id", chip["label"]!!.jsonPrimitive.content, item.chipLabel)
            assertEquals("primary $id", chip["primary"]!!.jsonPrimitive.content, DecisionEvidenceSanitizer.formatEvidencePrimaryLine(item))
            val secondary = chip["secondary"]
            val note = DecisionEvidenceSanitizer.cleanText(item.note).ifEmpty { null }
            if (secondary == null || secondary is JsonNull) assertNull("secondary $id", note)
            else assertEquals("secondary $id", secondary.jsonPrimitive.content, note)
        }
        val tombstone = cases.map { it.jsonObject }.single { it["id"]!!.jsonPrimitive.content == "stored_tombstone" }
        val tombstoneItem = parseSingle(tombstone["evidence"]!!.jsonObject)
        assertNull(tombstoneItem.note)
        assertNull(tombstoneItem.messageId)
        val plain = cases.map { it.jsonObject }.single { it["id"]!!.jsonPrimitive.content == "stored_plain" }
        assertEquals("u2", parseSingle(plain["evidence"]!!.jsonObject).messageId)
    }

    @Test
    fun invisibleOnlyQuotesAreInvalidAndControlCharsAreStrippedFromChip() {
        for (q in listOf("\u200B", "\uFEFF", "\u0007", "\u202E")) {
            assertEquals(false, DecisionEvidenceSanitizer.isValidStoredEvidenceItem(DecisionEvidenceItem(kind = "conversation_ref", quote = q)))
        }
        val item = DecisionEvidenceItem(kind = "conversation_ref", quote = "a\u202Eb")
        assertTrue(DecisionEvidenceSanitizer.isValidStoredEvidenceItem(item))
        assertEquals("“ab”", DecisionEvidenceSanitizer.formatEvidencePrimaryLine(item))
    }

    @Test
    fun stored03UnverifiedSuffixesMatchFixture() {
        val fx = loadFixture("03-stored-evidence-chips.json")
        val labels = fx["unverifiedLabels"]!!.jsonObject
        assertEquals(4, labels.size)
        assertEquals(4, fx["unverifiedCases"]!!.jsonArray.size)
        for ((code, label) in labels) {
            assertEquals(code, label.jsonPrimitive.content, DecisionUnverifiedItem("x", code = code).codeNoteKo)
        }
        for (elem in fx["unverifiedCases"]!!.jsonArray) {
            val case = elem.jsonObject
            val item = case["item"]!!.jsonObject
            val unverified = DecisionUnverifiedItem(item["text"]!!.jsonPrimitive.content, code = item["code"]?.jsonPrimitive?.contentOrNull)
            val line = listOfNotNull(unverified.text.takeIf(String::isNotEmpty), unverified.codeNoteKo).joinToString(" ")
            assertEquals(case["id"]!!.jsonPrimitive.content, case["expectedText"]!!.jsonPrimitive.content, line)
        }
    }

    @Test
    fun verification01ExpectedEvidenceProducesExpectedChips() {
        val fx = loadFixture("01-quote-verification.json")
        var checked = 0
        for (elem in fx["cases"]!!.jsonArray) {
            val case = elem.jsonObject
            val expected = case["expected"]!!.jsonObject
            val chips = expected["chips"]?.jsonArray ?: continue
            val evidence = expected["evidence"]!!.jsonArray
            val rendered = evidence.map {
                val item = parseSingle(it.jsonObject)
                assertTrue(DecisionEvidenceSanitizer.isValidStoredEvidenceItem(item))
                DecisionEvidenceSanitizer.formatEvidencePrimaryLine(item)
            }
            assertEquals(case["id"]!!.jsonPrimitive.content, chips.map { it.jsonPrimitive.content }, rendered)
            checked++
        }
        assertTrue(checked > 0)
    }

    @Test
    fun normalizeStoredDecisionKeepsCleanedConversationRefAndMovesInvalidToUnverified() {
        val claims = DecisionOptionClaims(
            impact = persistentListOf(
                DecisionEvidenceClaim(
                    "유효",
                    persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "a\u202Eb", messageId = "  u2\u200B ", note = "메모")),
                ),
                DecisionEvidenceClaim(
                    "빈 id",
                    persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "무중단", messageId = "\u200B ")),
                ),
                DecisionEvidenceClaim(
                    "무효",
                    persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "\u200B\uFEFF")),
                ),
            ),
        )
        val n = DecisionEvidenceSanitizer.normalizeStoredDecision(emptyList(), claims, DecisionCardEvidence())
        val kept = n.blockClaims.impact
        assertEquals(listOf("유효", "빈 id"), kept.map { it.text })
        val first = kept[0].evidence.single()
        assertEquals("ab", first.quote)
        assertEquals("u2", first.messageId)
        assertEquals("메모", first.note)
        assertNull(kept[1].evidence.single().messageId)
        assertEquals("무중단", kept[1].evidence.single().quote)
        val moved = n.evidence.unverified.single()
        assertEquals("무효", moved.text)
        assertEquals("invalid_evidence", moved.code)
        assertEquals("host", moved.origin)
    }

    @Test
    fun voteRefDisplayAndDedupMatchFixture() {
        val fx = loadFixture("03-stored-evidence-chips.json")
        val refCases = fx["voteRefCases"]!!.jsonArray
        val dedupCases = fx["voteRefDedupCases"]!!.jsonArray
        assertTrue(refCases.isNotEmpty() && dedupCases.isNotEmpty())
        for (elem in refCases) {
            val c = elem.jsonObject
            assertEquals(c["id"]!!.jsonPrimitive.content, c["display"]!!.jsonPrimitive.content, DecisionEvidenceSanitizer.voteRefDisplay(c["ref"]!!.jsonPrimitive.content))
        }
        for (elem in dedupCases) {
            val c = elem.jsonObject
            val refs = c["refs"]!!.jsonArray.map { it.jsonPrimitive.content }
            assertEquals(c["id"]!!.jsonPrimitive.content, c["display"]!!.jsonArray.map { it.jsonPrimitive.content }, DecisionEvidenceSanitizer.displayVoteRefs(refs))
        }
    }

    @Test
    fun splitHighlightComparesDisplayLabelsNotRawConversationRefs() {
        fun vote(src: String, vararg refs: String) = TriangulationVote(src, "a", "", persistentListOf(*refs))
        val sameLabel = DecisionTriangulation(
            outcome = "split",
            votes = persistentListOf(vote("proposer", "conv:verified:a", "file:x:1"), vote("paraphrase", "conv:verified:b", "file:x:1")),
        )
        assertEquals(emptySet<String>(), sameLabel.splitDifferingEvidenceRefs)
        val differing = DecisionTriangulation(
            outcome = "split",
            votes = persistentListOf(vote("proposer", "conv:verified:a"), vote("paraphrase", "conv:purged")),
        )
        assertEquals(setOf("대화 인용", "삭제된 인용"), differing.splitDifferingEvidenceRefs)
    }

    @Test
    fun noticeNamesOriginalExistenceCheck() {
        assertEquals("에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인", DecisionCardCopy.EVIDENCE_HEADER_NOTICE)
    }
}
