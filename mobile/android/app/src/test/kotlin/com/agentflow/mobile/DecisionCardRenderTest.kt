package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DecisionEvidenceChip
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.ui.screens.RoomOwnerCardView
import com.agentflow.mobile.ui.screens.RoomParticipantInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class DecisionCardRenderTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun assertNoForbiddenWording() {
        for (word in DecisionCardCopy.FORBIDDEN_WORDS) {
            composeRule.onAllNodesWithText(word, substring = true).assertCountEquals(0)
        }
    }

    @Test
    fun genUiDecisionCardRendersAllEvidenceFieldsCallbacksSafeLinksAndNoForbiddenWording() {
        var darkTheme by mutableStateOf(true)
        var selectedOption: Pair<String, String>? = null
        val openedUrls = mutableListOf<String>()
        val result = GenUiGateResult.Allowed(
            id = "gen-dc-1", botDisplayName = "설계 봇", kind = GenUiAllowedKind.SELECT_LIST, title = "배포 경로 선택",
            payload = GenUiPayload(
                options = listOf(
                    GenUiSelectOption(
                        id = "opt-a", title = "안 A", subtitle = "점진 전환",
                        impact = listOf(DecisionEvidenceClaim("핵심 모듈 1곳 변경", listOf(DecisionEvidenceItem(kind = "file_line", path = "src/core.rs", line = 42, lineEnd = 50)))),
                        pros = listOf(DecisionEvidenceClaim("테스트 전부 통과", listOf(DecisionEvidenceItem(kind = "command_output", command = "cargo test", output = "ok 12 passed")))),
                        cons = listOf(DecisionEvidenceClaim("초기 지연 발생", listOf(DecisionEvidenceItem(kind = "measured_value", metric = "cold_start", value = "18ms")))),
                    ),
                    GenUiSelectOption(
                        id = "opt-b", title = "안 B",
                        pros = listOf(DecisionEvidenceClaim("공식 문서 참고", listOf(DecisionEvidenceItem(kind = "link", url = "https://example.com/docs", title = "운영 가이드")))),
                    ),
                ),
                recommendation = DecisionRecommendation("opt-a", "회귀 위험이 낮습니다", listOf(DecisionEvidenceItem(kind = "file_line", path = "src/core.rs", line = 42))),
                unverified = listOf(DecisionUnverifiedItem("야간 부하 실측 필요", optionId = "opt-a", field = "cons", origin = "host", code = "no_evidence")),
                unverifiedOverflow = 2,
                triangulation = DecisionTriangulation(
                    mode = "auto", independence = "cross_provider", outcome = "agree",
                    votes = listOf(TriangulationVote("proposer", "opt-a", "최소 변경", listOf("file:src/core.rs:42"))),
                    evidenceCheck = TriangulationEvidenceCheck(verified = listOf("file:src/core.rs:42")),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    GenUiFrame(result, onOptionSelected = { b, o -> selectedOption = b to o }, onOpenUrl = { openedUrls += it })
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            listOf(
                DecisionCardCopy.EVIDENCE_HEADER_NOTICE, "회귀 위험이 낮습니다", "합의", "다른 프로바이더 확인",
                "파일 확인 1건", "영향 범위", "src/core.rs:42-50", "$ cargo test", "cold_start = 18ms",
                "운영 가이드", "[미확인]", "야간 부하 실측 필요", "외 2건",
            ).forEach { composeRule.onNodeWithText(it).performScrollTo().assertIsDisplayed() }
            assertNoForbiddenWording()
            assertTrue(composeRule.onNodeWithText("합의").performScrollTo().getUnclippedBoundsInRoot().right.value <= 360.5f)
        }
        composeRule.onNodeWithText("운영 가이드").performScrollTo().performClick()
        assertEquals(listOf("https://example.com/docs"), openedUrls)
        composeRule.onNode(hasText("안 A") and hasClickAction()).performScrollTo().performClick()
        assertEquals("gen-dc-1" to "opt-a", selectedOption)
    }

    @Test
    fun roomCardRendersMissingEnvelopeLegacyNullSplitAndAbstainWithoutInventingAgreement() {
        val baseOption = RoomOwnerCardOption("opt-1", RoomCardActionKind.START_CODING_NEW_BRANCH, "새 브랜치")
        val altOption = RoomOwnerCardOption("opt-2", RoomCardActionKind.SAVE_RESEARCH_ARTIFACT, "문서 저장")
        var currentCard by mutableStateOf(
            RoomOwnerCard("c-missing", RoomOwnerCardKind.ACTION_PROPOSAL, status = RoomOwnerCardStatus.PENDING, options = listOf(baseOption), evidenceJson = "{}", hasEmptyEvidenceEnvelope = true),
        )
        var committedId: String? = null
        val participants = listOf(RoomParticipantInfo("bot-1", "설계 봇", "design", "bot-1", BotCharacterState.IDLE, null))

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    RoomOwnerCardView(currentCard, participants, 1_000L, true, true, false, false, false, {}, { committedId = it.optionId }, {})
                }
            }
        }

        composeRule.onNodeWithText("근거 미제시").performScrollTo().assertIsDisplayed()
        assertNoForbiddenWording()

        currentCard = RoomOwnerCard("c-legacy", RoomOwnerCardKind.ACTION_PROPOSAL, options = listOf(baseOption), evidenceJson = null)
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("근거 미제시").assertCountEquals(0)
        composeRule.onAllNodesWithText(DecisionCardCopy.EVIDENCE_HEADER_NOTICE).assertCountEquals(0)

        currentCard = RoomOwnerCard(
            cardId = "c-split", kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            options = listOf(
                baseOption.copy(claims = DecisionOptionClaims(impact = listOf(DecisionEvidenceClaim("브랜치 생성", listOf(DecisionEvidenceItem(kind = "file_line", path = "a.rs", line = 1)))))),
                altOption,
            ),
            evidence = DecisionCardEvidence(
                triangulation = DecisionTriangulation(
                    mode = "manual", independence = "same_provider", outcome = "split",
                    votes = listOf(
                        TriangulationVote("proposer", "opt-1", "구현 우선", listOf("file:a.rs:1")),
                        TriangulationVote("paraphrase", "opt-2", "문서 먼저", listOf("file:b.rs:2")),
                    ),
                ),
            ),
        )
        composeRule.waitForIdle()
        listOf("갈림", "같은 프로바이더 확인", "file:b.rs:2").forEach { composeRule.onNodeWithText(it).performScrollTo().assertIsDisplayed() }
        composeRule.onNode(hasText("새 브랜치로 코딩 시작") and hasClickAction()).performScrollTo().performClick()
        assertEquals("opt-1", committedId)
        assertNoForbiddenWording()

        currentCard = currentCard.copy(
            cardId = "c-abstain",
            evidence = DecisionCardEvidence(triangulation = DecisionTriangulation(mode = "auto", independence = "same_provider", outcome = "abstain")),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithText("교차 확인 실패").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("같은 프로바이더 확인").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("합의", substring = true).assertCountEquals(0)
        assertNoForbiddenWording()
    }

    @Test
    fun unsafeLinksNeverOpenAndUnknownFieldsDegradeToPlainCard() {
        val openedUrls = mutableListOf<String>()
        val unknownResult = GenUiGateResult.Allowed(
            id = "gen-unk", botDisplayName = "봇", kind = GenUiAllowedKind.SELECT_LIST, title = "기본 선택",
            payload = GenUiPayload(
                options = listOf(GenUiSelectOption("a", "기본 안", "일반 카드")),
                triangulation = DecisionTriangulation(mode = "off", outcome = "agree", independence = "same_provider"),
            ),
        )
        val bidi = "\u202E\u001B\uDB40\uDC01"

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.width(360.dp)) {
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "link", url = "javascript:alert(1)$bidi"), Modifier.fillMaxWidth()) { openedUrls += it }
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "link", url = "data:text/html,<h1>x</h1>"), Modifier.fillMaxWidth()) { openedUrls += it }
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "link", url = "file:///etc/passwd"), Modifier.fillMaxWidth()) { openedUrls += it }
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "file_line", path = "src/clean.kt$bidi", line = 7), Modifier.fillMaxWidth())
                    GenUiFrame(unknownResult)
                }
            }
        }

        listOf("javascript:alert(1)", "data:text/html,<h1>x</h1>", "file:///etc/passwd").forEach {
            composeRule.onNodeWithText(it).assertHasNoClickAction().performClick()
        }
        assertTrue(openedUrls.isEmpty())
        composeRule.onNodeWithText("src/clean.kt:7").assertIsDisplayed()
        composeRule.onNodeWithText("기본 안").assertIsDisplayed()
        composeRule.onAllNodesWithText("합의", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText(DecisionCardCopy.EVIDENCE_HEADER_NOTICE).assertCountEquals(0)
        assertNoForbiddenWording()
    }
}
