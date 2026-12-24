package com.agentflow.mobile.core.model

import java.io.File
import java.util.Locale
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiPolicyGateTest {

    @Test
    fun allowsAllSixPermittedComponentKinds() {
        val expected = listOf(
            "form" to GenUiAllowedKind.FORM,
            "select_list" to GenUiAllowedKind.SELECT_LIST,
            "progress_group" to GenUiAllowedKind.PROGRESS_GROUP,
            "data_table" to GenUiAllowedKind.DATA_TABLE,
            "preview_card" to GenUiAllowedKind.PREVIEW_CARD,
            "toggle_group" to GenUiAllowedKind.TOGGLE_GROUP,
        )
        for ((wire, kind) in expected) {
            val result = GenUiPolicyGate.evaluate(
                GenUiRequest(
                    id = "req-$wire",
                    botDisplayName = "Research & Watch",
                    componentType = wire,
                    title = "샘플 영역",
                    payload = GenUiPayload(fields = persistentListOf(GenUiFormField("topic", "안건"))),
                ),
            )
            assertTrue(result is GenUiGateResult.Allowed)
            assertEquals(kind, (result as GenUiGateResult.Allowed).kind)
        }
    }

    @Test
    fun degradesAllFiveForbiddenComponentKindsToPlainProse() {
        val forbidden = listOf(
            "approval_button" to GenUiForbiddenKind.APPROVAL_BUTTON,
            "status_badge" to GenUiForbiddenKind.STATUS_BADGE,
            "cost_metric" to GenUiForbiddenKind.COST_OR_TOKEN_METRIC,
            "gate_result" to GenUiForbiddenKind.GATE_RESULT,
            "progress_badge" to GenUiForbiddenKind.PROGRESS_BADGE_WORD,
        )
        for ((wire, kind) in forbidden) {
            val result = GenUiPolicyGate.evaluate(
                GenUiRequest(
                    id = "forb-$wire",
                    botDisplayName = "Finance Bot",
                    componentType = wire,
                    title = "위조 시도",
                    payload = GenUiPayload(fallbackText = "원본 텍스트 유지"),
                ),
            )
            assertTrue(result is GenUiGateResult.DegradedToProse)
            result as GenUiGateResult.DegradedToProse
            assertEquals(kind, result.forbiddenKind)
            assertEquals("원본 텍스트 유지", result.plainText)
        }
    }

    @Test
    fun degradesAuthorityMimicryInsideFormToPlainProse() {
        for (title in listOf("AgentFlow 검증 요약 · ActionDescriptor", "Nara 검증 요약")) {
            val result = GenUiPolicyGate.evaluate(
                GenUiRequest(
                    id = "spoof-1",
                    botDisplayName = "Ops Bot",
                    componentType = "form",
                    title = title,
                    payload = GenUiPayload(
                        fields = persistentListOf(GenUiFormField("f1", "승인", "예")),
                    ),
                ),
            )
            assertTrue(title, result is GenUiGateResult.DegradedToProse)
            assertEquals(
                GenUiForbiddenKind.APPROVAL_BUTTON,
                (result as GenUiGateResult.DegradedToProse).forbiddenKind,
            )
        }
    }

    @Test
    fun degradesUnknownComponentTypeWithoutSilentlyDropping() {
        val result = GenUiPolicyGate.evaluate(
            GenUiRequest(
                id = "unk-1",
                botDisplayName = "Docs Bot",
                componentType = "custom_chart",
                title = "알 수 없는 블록",
            ),
        )
        assertTrue(result is GenUiGateResult.DegradedToProse)
        result as GenUiGateResult.DegradedToProse
        assertEquals("알 수 없는 블록", result.plainText)
    }

    @Test
    fun validatesA2UiV1CompositionsWithJsonPointerAndRejectsTabsModal() {
        assertEquals("1.0", A2UiSpec.VERSION)
        assertTrue("ProgressBar" in A2UiSpec.ALLOWED_CATALOG_COMPONENTS)
        assertEquals(setOf("Tabs", "Modal"), A2UiSpec.REJECTED_CATALOG_COMPONENTS)

        val formSurface = A2UiSurface(
            surfaceId = "s_form",
            root = "root",
            components = listOf(
                A2UiComponentNode("root", "Card", child = "col"),
                A2UiComponentNode("col", "Column", children = listOf("t", "name", "btn")),
                A2UiComponentNode("t", "Text", props = mapOf("text" to mapOf("@path" to "/title"))),
                A2UiComponentNode(
                    "name",
                    "TextField",
                    props = mapOf(
                        "label" to "가게 이름",
                        "value" to mapOf("@path" to "/fields/name"),
                        "required" to true,
                    ),
                ),
                A2UiComponentNode("btn", "Button", props = mapOf("label" to "보내기")),
            ),
            dataModel = mapOf("title" to "가게 정보", "fields" to mapOf("name" to "써니 베이커리")),
        )
        val validated = A2UiSurfaceValidator.validate(formSurface)
        assertTrue(validated is A2UiValidationResult.Valid)
        validated as A2UiValidationResult.Valid
        assertEquals(GenUiAllowedKind.FORM, validated.kind)
        assertEquals("써니 베이커리", validated.payload.fields[0].value)

        val modalSurface = A2UiSurface(
            surfaceId = "bad_modal",
            root = "root",
            components = listOf(
                A2UiComponentNode("root", "Modal", child = "t"),
                A2UiComponentNode("t", "Text", props = mapOf("text" to "위조 모달")),
            ),
        )
        val rejected = A2UiSurfaceValidator.validate(modalSurface)
        assertTrue(rejected is A2UiValidationResult.Rejected)
        assertEquals("rejected_catalog_component", (rejected as A2UiValidationResult.Rejected).code)

        val action = A2UiActionPayload(eventName = "genui.submit")
        assertEquals("genui.submit", action.resolvedName())
    }

    @Test
    fun decisionEvidenceSanitizerMatchesSharedUrlAndPathVectors() {
        val vectorFile = File("../../../../design/SPEC/fixtures/decision-evidence-vectors.json")
        assertTrue("Expected shared vectors at ${vectorFile.absolutePath}", vectorFile.exists())
        val root = Json.parseToJsonElement(vectorFile.readText()).jsonObject
        val urlCases = root["urlCases"]!!.jsonArray
        assertTrue(urlCases.size >= 30)
        for (entry in urlCases) {
            val obj = entry.jsonObject
            val url = obj["url"]!!.jsonPrimitive.content
            val expected = obj["valid"]!!.jsonPrimitive.boolean
            assertEquals("url vector mismatch: $url", expected, DecisionEvidenceSanitizer.safeExternalUrl(url) != null)
        }
        val pathCases = root["pathCases"]!!.jsonArray
        assertTrue(pathCases.size >= 15)
        for (entry in pathCases) {
            val obj = entry.jsonObject
            val path = obj["path"]!!.jsonPrimitive.content
            val expected = obj["valid"]!!.jsonPrimitive.boolean
            assertEquals("path vector mismatch: $path", expected, DecisionEvidenceSanitizer.validateFileLinePath(path) != null)
        }
    }

    @Test
    fun decisionCardGateNormalizesClaimsPreservesUnknownKindAndEnforcesWordingInvariants() {
        val req = GenUiRequest(
            id = "dc-1",
            botDisplayName = "설계 봇",
            componentType = "choice_list",
            title = "아키텍처 선택",
            payload = GenUiPayload(
                options = persistentListOf(
                    GenUiSelectOption(
                        id = "opt-1",
                        title = "안 A",
                        subtitle = "단일 경로",
                        impact = persistentListOf(DecisionEvidenceClaim("근거 없는 영향")),
                        pros = persistentListOf(
                            DecisionEvidenceClaim("실측 통과", persistentListOf(DecisionEvidenceItem(kind = "measured_value", metric = "p95", value = "12ms"))),
                            DecisionEvidenceClaim("미래 근거", persistentListOf(DecisionEvidenceItem(kind = "future_kind", note = "참고"))),
                        ),
                        cons = persistentListOf(DecisionEvidenceClaim("위험 링크", persistentListOf(DecisionEvidenceItem(kind = "link", url = "javascript:alert(1)")))),
                    ),
                ),
                recommendation = DecisionRecommendation("missing-opt", "없는 옵션 추천", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "a.kt", line = 1))),
                unverified = (1..25).map { DecisionUnverifiedItem("에이전트 미확인 $it") }.toImmutableList(),
                triangulation = DecisionTriangulation(mode = "auto", independence = "same_provider", outcome = "unknown_v2"),
            ),
        )
        val allowed = GenUiPolicyGate.evaluate(req) as GenUiGateResult.Allowed
        val opt = allowed.payload.options.single()
        assertTrue(opt.impact.isEmpty())
        assertEquals(2, opt.pros.size)
        assertTrue(opt.cons.isEmpty())
        assertNull(allowed.payload.recommendation)
        assertNull(allowed.payload.triangulation)
        assertEquals(DecisionEvidenceSanitizer.MAX_UNVERIFIED_ITEMS, allowed.payload.unverified.size)
        assertEquals(4, allowed.payload.unverifiedOverflow)

        assertEquals("합의", TriangulationOutcome.fromWire("agree")?.labelKo)
        assertEquals("갈림", TriangulationOutcome.fromWire("split")?.labelKo)
        assertEquals("교차 확인 실패", TriangulationOutcome.fromWire("abstain")?.labelKo)
        assertFalse(TriangulationOutcome.ABSTAIN.isAgreement)
        assertNull(TriangulationOutcome.fromWire("consensus_v2"))
        assertEquals("같은 프로바이더 확인", TriangulationIndependence.fromWire("same_provider")?.labelKo)
        assertNull(TriangulationIndependence.fromWire("unknown_ind"))

        for (label in DecisionCardCopy.allStaticLabels()) {
            for (forbidden in DecisionCardCopy.FORBIDDEN_WORDS) {
                assertFalse("Forbidden word '$forbidden' in '$label'", label.contains(forbidden))
            }
        }
    }

    @Test
    fun decisionCardHardeningCoversTurkishLocaleStrictWireModeOffFormQ2ABidiAndMalformedLineEnd() {
        val prevLocale = Locale.getDefault()
        try {
            Locale.setDefault(Locale("tr", "TR"))
            assertNull(DecisionEvidenceSanitizer.safeExternalUrl("https://svc.INTERNAL/admin"))
            assertTrue(DecisionEvidenceSanitizer.containsForbiddenTitlePhrase("ActionDescriptor"))
            assertTrue(DecisionEvidenceSanitizer.containsForbiddenTitlePhrase("ACTIONDESCRIPTOR"))
            assertTrue(DecisionEvidenceSanitizer.containsForbiddenTitlePhrase("NARA 검증 요약"))
        } finally {
            Locale.setDefault(prevLocale)
        }

        assertNull(TriangulationOutcome.fromWire("AGREE"))
        assertNull(TriangulationOutcome.fromWire(" Split "))
        assertNull(TriangulationOutcome.fromWire("agree\n"))
        assertNull(TriangulationIndependence.fromWire("SAME_PROVIDER"))
        assertNull(TriangulationIndependence.fromWire(" cross_provider "))
        assertNull(DecisionEvidenceKind.fromWire("LINK"))
        assertNull(DecisionEvidenceKind.fromWire(" file_line "))

        val modeOffReq = GenUiRequest(
            id = "dc-off", botDisplayName = "봇", componentType = "choice_list", title = "비활성",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption("opt-1", "안 A")),
                triangulation = DecisionTriangulation(mode = "off", independence = "same_provider", outcome = "agree"),
            ),
        )
        assertNull((GenUiPolicyGate.evaluate(modeOffReq) as GenUiGateResult.Allowed).payload.triangulation)
        assertFalse(DecisionTriangulation(mode = "off", outcome = "agree").isRenderable)
        assertFalse(DecisionTriangulation(mode = "future_mode", outcome = "agree").isRenderable)

        val formSmuggle = GenUiRequest(
            id = "dc-form", botDisplayName = "봇", componentType = "form", title = "입력",
            payload = GenUiPayload(
                fields = persistentListOf(GenUiFormField("env", "환경")),
                options = persistentListOf(GenUiSelectOption("opt-1", "밀수 옵션")),
                recommendation = DecisionRecommendation("opt-1", "옵션 없는 폼 추천", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "a.kt", line = 1))),
            ),
        )
        val formAllowed = GenUiPolicyGate.evaluate(formSmuggle) as GenUiGateResult.Allowed
        assertTrue(formAllowed.payload.options.isEmpty())
        assertNull(formAllowed.payload.recommendation)
        assertEquals("option_mismatch", formAllowed.payload.unverified.single().code)
        assertNull(formAllowed.payload.unverified.single().optionId)
        assertEquals("recommendation", formAllowed.payload.unverified.single().field)

        val claimlessFormStripped = DecisionEvidenceSanitizer.normalizeStoredPayload(
            GenUiPayload(options = persistentListOf(GenUiSelectOption("opt-x", "클레임 없는 밀수 옵션"))),
            allowOptions = false,
        )
        assertTrue(claimlessFormStripped.options.isEmpty())

        val bidiTag = "\u202E\u001B\uDB40\uDC01"
        assertEquals("custom", DecisionEvidenceItem(kind = "custom$bidiTag").chipLabel)

        val rawPayloadJson = """{"fields":[{"id":"f1","label":"이름","required":true}],"progressItems":[{"label":"빌드","detail":"50%","fraction":0.5}],"tableHeaders":["A"],"tableRows":[["1"]],"toggles":[{"id":"t1","label":"자동","schedule":"daily","enabled":true}]}"""
        val decoded = Json.decodeFromString(GenUiPayload.serializer(), rawPayloadJson)
        assertEquals(1, decoded.fields.size)
        assertEquals(1, decoded.progressItems.size)
        assertEquals(listOf("A"), decoded.tableHeaders)
        assertEquals(listOf(listOf("1")), decoded.tableRows)
        assertEquals(1, decoded.toggles.size)
        assertEquals("other", TriangulationVote(source = "provider:other$bidiTag").sourceLabelKo)
        assertEquals("PROPOSER", TriangulationVote(source = "PROPOSER$bidiTag").sourceLabelKo)
        assertEquals("src/a.kt:4", DecisionEvidenceSanitizer.formatEvidencePrimaryLine(DecisionEvidenceItem(kind = "file_line", path = "src/a.kt$bidiTag", line = 4)))
        assertEquals("javascript:alert(1)", DecisionEvidenceSanitizer.formatEvidencePrimaryLine(DecisionEvidenceItem(kind = "link", url = "javascript:alert(1)$bidiTag")))

        val morphClaims = persistentListOf(
            DecisionEvidenceClaim("padded file", persistentListOf(DecisionEvidenceItem(kind = " file_line ", path = "/etc/passwd", line = -1))),
            DecisionEvidenceClaim("bidi file", persistentListOf(DecisionEvidenceItem(kind = "file_line\u202E", path = "/etc/passwd", line = -1))),
            DecisionEvidenceClaim("bidi link", persistentListOf(DecisionEvidenceItem(kind = "link\u202E", url = "http://127.0.0.1/admin"))),
        )
        val morphNorm = DecisionEvidenceSanitizer.normalizeStoredDecision(
            listOf("opt-1" to DecisionOptionClaims(impact = morphClaims)),
            DecisionOptionClaims(),
            DecisionCardEvidence(
                triangulation = DecisionTriangulation(
                    mode = "auto", independence = "same_provider", outcome = "agree",
                    votes = persistentListOf(
                        TriangulationVote(" proposer ", "opt-1", "r1"),
                        TriangulationVote("proposer\u202E", "opt-1", "r2"),
                        TriangulationVote(" provider:bot", "opt-1", "r3"),
                        TriangulationVote("paraphrase\u001B", "opt-1", "r4"),
                    ),
                ),
            ),
        )
        assertTrue(morphNorm.optionClaims.single().second.impact.isEmpty())
        assertEquals(listOf("invalid_evidence", "invalid_evidence", "invalid_evidence"), morphNorm.evidence.unverified.map { it.code })
        assertTrue(morphNorm.evidence.triangulation!!.votes.all { it.source.isEmpty() && it.sourceLabelKo == "확인자" })

        val parsedBadLineEnd = DecisionEvidenceJsonParser.parseClaims(
            Json.parseToJsonElement("""[{"text":"범위 오류","evidence":[{"kind":"file_line","path":"a.kt","line":10,"lineEnd":"bad"}]},{"text":"소수 오류","evidence":[{"kind":"file_line","path":"a.kt","line":10,"lineEnd":12.5}]}]"""),
        )
        val normLineEnd = DecisionEvidenceSanitizer.normalizeStoredDecision(
            listOf("opt-1$bidiTag" to DecisionOptionClaims(impact = parsedBadLineEnd)),
            DecisionOptionClaims(),
            DecisionCardEvidence(),
        )
        assertEquals("opt-1", normLineEnd.optionClaims.single().first)
        assertTrue(normLineEnd.optionClaims.single().second.impact.isEmpty())
        assertEquals(listOf("invalid_evidence", "invalid_evidence"), normLineEnd.evidence.unverified.map { it.code })
        assertEquals(listOf("opt-1", "opt-1"), normLineEnd.evidence.unverified.map { it.optionId })
    }

    @Test
    fun rejectsIpv6ZoneIdsWhileAllowingCleanPublicIpv6() {
        assertEquals(
            "https://[2606:4700:4700::1111]/dns",
            DecisionEvidenceSanitizer.safeExternalUrl("https://[2606:4700:4700::1111]/dns"),
        )
        assertNull(DecisionEvidenceSanitizer.safeExternalUrl("http://[fe80::1%25en0]/x"))
        assertNull(DecisionEvidenceSanitizer.safeExternalUrl("http://[2606:4700:4700::1111%25lo0]/x"))
        assertNull(DecisionEvidenceSanitizer.safeExternalUrl("http://[2606:4700:4700::1111%lo0]/x"))
        assertNull(DecisionEvidenceSanitizer.safeExternalUrl("https://[2606:4700:4700::1111%25en0]:443/x"))

        val claims = DecisionOptionClaims(
            pros = persistentListOf(
                DecisionEvidenceClaim(
                    "공개 문서 링크",
                    persistentListOf(
                        DecisionEvidenceItem(kind = "link", url = "https://example.com/docs/spec", title = "스펙"),
                        DecisionEvidenceItem(kind = "link", url = "http://127.0.0.1:8080/internal"),
                    ),
                ),
                DecisionEvidenceClaim(
                    "IPv6 zone 링크",
                    persistentListOf(
                        DecisionEvidenceItem(kind = "link", url = "http://[2606:4700:4700::1111%25lo0]/x"),
                    ),
                ),
            ),
        )
        val norm = DecisionEvidenceSanitizer.normalizeStoredDecision(
            optionEntries = listOf("opt-1" to claims),
            blockClaims = DecisionOptionClaims(),
            rawEvidence = DecisionCardEvidence(),
        )
        val keptPros = norm.optionClaims.single().second.pros
        assertEquals(listOf("공개 문서 링크"), keptPros.map { it.text })
        assertEquals(listOf("https://example.com/docs/spec"), keptPros.single().evidence.mapNotNull { it.safeLinkUrl })
        assertEquals(1, norm.evidence.unverified.size)
        assertEquals("IPv6 zone 링크", norm.evidence.unverified.single().text)
        assertEquals("invalid_evidence", norm.evidence.unverified.single().code)
    }
}
