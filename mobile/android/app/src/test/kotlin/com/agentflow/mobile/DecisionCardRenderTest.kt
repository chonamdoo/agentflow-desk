package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DecisionEvidenceChip
import com.agentflow.mobile.core.designsystem.components.GenUiFrame
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.*
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.ui.screens.RoomOwnerCardView
import com.agentflow.mobile.ui.screens.SessionMessageRow
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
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
                options = persistentListOf(
                    GenUiSelectOption(
                        id = "opt-a", title = "안 A", subtitle = "점진 전환",
                        impact = persistentListOf(DecisionEvidenceClaim("핵심 모듈 1곳 변경", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "src/core.rs", line = 42, lineEnd = 50)))),
                        pros = persistentListOf(DecisionEvidenceClaim("테스트 전부 통과", persistentListOf(DecisionEvidenceItem(kind = "command_output", command = "cargo test", output = "ok 12 passed")))),
                        cons = persistentListOf(DecisionEvidenceClaim("초기 지연 발생", persistentListOf(DecisionEvidenceItem(kind = "measured_value", metric = "cold_start", value = "18ms")))),
                    ),
                    GenUiSelectOption(
                        id = "opt-b", title = "안 B",
                        pros = persistentListOf(DecisionEvidenceClaim("공식 문서 참고", persistentListOf(DecisionEvidenceItem(kind = "link", url = "https://example.com/docs", title = "운영 가이드")))),
                    ),
                ),
                recommendation = DecisionRecommendation("opt-a", "회귀 위험이 낮습니다", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "src/core.rs", line = 42))),
                unverified = persistentListOf(DecisionUnverifiedItem("야간 부하 실측 필요", optionId = "opt-a", field = "cons", origin = "host", code = "no_evidence")),
                unverifiedOverflow = 2,
                triangulation = DecisionTriangulation(
                    mode = "auto", independence = "cross_provider", outcome = "agree",
                    votes = persistentListOf(TriangulationVote("proposer", "opt-a", "최소 변경", persistentListOf("file:src/core.rs:42"))),
                    evidenceCheck = TriangulationEvidenceCheck(verified = persistentListOf("file:src/core.rs:42")),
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
        var darkTheme by mutableStateOf(true)
        val baseOption = RoomOwnerCardOption("opt-1", RoomCardActionKind.START_CODING_NEW_BRANCH, "새 브랜치")
        val altOption = RoomOwnerCardOption("opt-2", RoomCardActionKind.SAVE_RESEARCH_ARTIFACT, "문서 저장")
        var currentCard by mutableStateOf(
            RoomOwnerCard("c-missing", RoomOwnerCardKind.ACTION_PROPOSAL, status = RoomOwnerCardStatus.PENDING, options = persistentListOf(baseOption), evidenceJson = "{}", hasEmptyEvidenceEnvelope = true),
        )
        var committedId: String? = null

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    RoomOwnerCardView(currentCard, "설계 봇", currentCard.effectiveStatus(1_000L), true, true, false, false, false, {}, { committedId = it.optionId }, {})
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText("근거 미제시").performScrollTo().assertIsDisplayed()
            assertNoForbiddenWording()
        }

        currentCard = RoomOwnerCard("c-legacy", RoomOwnerCardKind.ACTION_PROPOSAL, options = persistentListOf(baseOption), evidenceJson = null)
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("근거 미제시").assertCountEquals(0)
        composeRule.onAllNodesWithText(DecisionCardCopy.EVIDENCE_HEADER_NOTICE).assertCountEquals(0)

        currentCard = RoomOwnerCard(
            cardId = "c-split", kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            options = persistentListOf(
                baseOption.copy(claims = DecisionOptionClaims(impact = persistentListOf(DecisionEvidenceClaim("브랜치 생성", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "a.rs", line = 1)))))),
                altOption,
            ),
            evidence = DecisionCardEvidence(
                triangulation = DecisionTriangulation(
                    mode = "manual", independence = "same_provider", outcome = "split",
                    votes = persistentListOf(
                        TriangulationVote("proposer", "opt-1", "구현 우선", persistentListOf("file:a.rs:1")),
                        TriangulationVote("paraphrase", "opt-2", "문서 먼저", persistentListOf("file:b.rs:2")),
                    ),
                ),
            ),
        )
        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            listOf("갈림", "같은 프로바이더 확인", "file:b.rs:2").forEach { composeRule.onNodeWithText(it).performScrollTo().assertIsDisplayed() }
            assertNoForbiddenWording()
        }
        composeRule.onNode(hasText("새 브랜치로 코딩 시작") and hasClickAction()).performScrollTo().performClick()
        assertEquals("opt-1", committedId)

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
                options = persistentListOf(GenUiSelectOption("a", "기본 안", "일반 카드")),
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

    @Test
    fun ipv6ZoneLinksAreNeverClickableWhileCleanPublicIpv6OpensInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        val openedUrls = mutableListOf<String>()
        val zonePublicUrl = "http://[2606:4700:4700::1111%25lo0]/x"
        val zoneLinkLocalUrl = "http://[fe80::1%25en0]/x"
        val cleanPublicIpv6Url = "https://[2606:4700:4700::1111]/dns"

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Column(Modifier.width(360.dp)) {
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "link", url = zonePublicUrl), Modifier.fillMaxWidth()) { openedUrls += it }
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "link", url = zoneLinkLocalUrl), Modifier.fillMaxWidth()) { openedUrls += it }
                    DecisionEvidenceChip(DecisionEvidenceItem(kind = "link", url = cleanPublicIpv6Url, title = "공개 IPv6"), Modifier.fillMaxWidth()) { openedUrls += it }
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText(zonePublicUrl).assertHasNoClickAction().performClick()
            composeRule.onNodeWithText(zoneLinkLocalUrl).assertHasNoClickAction().performClick()
            composeRule.onNodeWithText("공개 IPv6").assertHasClickAction()
            assertNoForbiddenWording()
        }
        assertTrue(openedUrls.isEmpty())
        composeRule.onNodeWithText("공개 IPv6").performClick()
        assertEquals(listOf(cleanPublicIpv6Url), openedUrls)
    }

    @Test
    fun splitVoteConversationRefsRenderDisplayLabelsAndNeverRawConvPrefix() {
        val result = GenUiGateResult.Allowed(
            id = "gen-votes", botDisplayName = "설계 봇", kind = GenUiAllowedKind.SELECT_LIST, title = "교차 확인",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption("a", "안 A"), GenUiSelectOption("b", "안 B")),
                triangulation = DecisionTriangulation(
                    mode = "auto", independence = "cross_provider", outcome = "split",
                    votes = persistentListOf(
                        TriangulationVote("proposer", "a", "A 선택", persistentListOf("conv:verified:u1", "conv:verified:u2")),
                        TriangulationVote("paraphrase", "b", "B 선택", persistentListOf("conv:purged")),
                    ),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) { GenUiFrame(result) }
            }
        }

        composeRule.onNodeWithText("대화 인용").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("삭제된 인용").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("대화 인용", useUnmergedTree = true).assertCountEquals(1)
        composeRule.onAllNodesWithText("conv:", substring = true, useUnmergedTree = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("conv:", substring = true).assertCountEquals(0)
    }

    @Test
    fun conversationRefChipsRenderQuoteNoteTombstoneAndNotFoundSuffix() {
        val longQuote = "가".repeat(81)
        val result = GenUiGateResult.Allowed(
            id = "gen-conv", botDisplayName = "설계 봇", kind = GenUiAllowedKind.SELECT_LIST, title = "대화 근거",
            payload = GenUiPayload(
                options = persistentListOf(
                    GenUiSelectOption(
                        id = "opt-a", title = "안 A",
                        impact = persistentListOf(
                            DecisionEvidenceClaim("제약 준수", persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "무중단으로 해 주세요", messageId = "u2", note = "소유자 제약"))),
                            DecisionEvidenceClaim("삭제된 대화", persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = "[삭제된 인용]"))),
                            DecisionEvidenceClaim("긴 인용", persistentListOf(DecisionEvidenceItem(kind = "conversation_ref", quote = longQuote))),
                        ),
                    ),
                ),
                unverified = persistentListOf(DecisionUnverifiedItem("사용자 제약을 지킨다", optionId = "opt-a", field = "impact", origin = "host", code = "quote_not_found")),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) { GenUiFrame(result) }
            }
        }

        composeRule.onAllNodesWithText("대화", useUnmergedTree = true).assertCountEquals(3)
        composeRule.onNodeWithText("“무중단으로 해 주세요”").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("소유자 제약").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("“[삭제된 인용]”").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("“" + "가".repeat(79) + "…”").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("사용자 제약을 지킨다 (대화에 없음)").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText(DecisionCardCopy.EVIDENCE_HEADER_NOTICE).performScrollTo().assertIsDisplayed()
        assertNoForbiddenWording()
    }

    @Test
    fun sessionDetailDtoConversationRefMapsAndRendersInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        val blocksJson = """[{"fenceIndex":0,"block":{"kind":"choice_list","title":"예산 준수 방안","content":{
            "options":[
                {"id":"opt-a","title":"월 5만원 상한 유지","pros":[{"text":"소유자 예산 제약 준수","evidence":[{"kind":"conversation_ref","messageId":"u-owner-1","quote":"월 5만원을 넘으면 안 돼요","note":"소유자 입력"}]}]},
                {"id":"opt-b","title":"예산 상향"}
            ],
            "unverified":[{"text":"월 50만원까지 확대 가능","optionId":"opt-b","field":"pros","origin":"host","code":"quote_not_found"}]
        }}}]"""
        val item = JsonObject(
            mapOf(
                "id" to JsonPrimitive("a-1"),
                "kind" to JsonPrimitive("assistant_message"),
                "text" to JsonPrimitive("예산 기준안을 선택하세요.\n```a2ui\n{}\n```"),
                "genuiBlocks" to Json.parseToJsonElement(blocksJson),
            ),
        )
        val dto = SessionDetailResponseDto(
            items = listOf(SessionItemDto(sessionId = "s-dc4", turnId = "t-1", position = 2, item = item)),
        )
        val mapped = DeskMappers.mapSessionDetail(dto, "s-dc4").messages.single()
        val submitted = mutableListOf<String>()

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(mapped, onChoiceSubmit = { submitted += it })
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText(DecisionCardCopy.EVIDENCE_HEADER_NOTICE).performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("대화", useUnmergedTree = true).performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("“월 5만원을 넘으면 안 돼요”").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("소유자 입력").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("월 50만원까지 확대 가능 (대화에 없음)").performScrollTo().assertIsDisplayed()
            composeRule.onAllNodesWithText("u-owner-1", substring = true, useUnmergedTree = true).assertCountEquals(0)
            assertNoForbiddenWording()
        }
        composeRule.onNode(hasText("월 5만원 상한 유지") and hasClickAction()).performScrollTo().performClick()
        composeRule.onNodeWithText("선택").performScrollTo().performClick()
        assertEquals(listOf("월 5만원 상한 유지"), submitted)
    }

    @Test
    fun roomSplitVoteConversationRefsRenderDisplayLabelsInDarkAndLight() {
        var darkTheme by mutableStateOf(true)
        val opt1 = RoomOwnerCardOption("opt-1", RoomCardActionKind.START_CODING_NEW_BRANCH, "새 브랜치")
        val opt2 = RoomOwnerCardOption("opt-2", RoomCardActionKind.SAVE_RESEARCH_ARTIFACT, "문서 저장")
        val card = RoomOwnerCard(
            cardId = "c-conv-split",
            kind = RoomOwnerCardKind.ACTION_PROPOSAL,
            status = RoomOwnerCardStatus.PENDING,
            options = persistentListOf(opt1, opt2),
            evidence = DecisionCardEvidence(
                triangulation = DecisionTriangulation(
                    mode = "auto",
                    independence = "cross_provider",
                    outcome = "split",
                    votes = persistentListOf(
                        TriangulationVote("proposer", "opt-1", "A 선택", persistentListOf("conv:verified:u1", "conv:verified:u2")),
                        TriangulationVote("paraphrase", "opt-2", "B 선택", persistentListOf("conv:purged")),
                    ),
                ),
            ),
        )

        composeRule.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    RoomOwnerCardView(card, "설계 봇", card.effectiveStatus(1_000L), true, true, false, false, false, {}, {}, {})
                }
            }
        }

        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            composeRule.onNodeWithText("대화 인용").performScrollTo().assertIsDisplayed()
            composeRule.onNodeWithText("삭제된 인용").performScrollTo().assertIsDisplayed()
            composeRule.onAllNodesWithText("대화 인용", useUnmergedTree = true).assertCountEquals(1)
            composeRule.onAllNodesWithText("conv:", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("u1", substring = true, useUnmergedTree = true).assertCountEquals(0)
            composeRule.onAllNodesWithText("u2", substring = true, useUnmergedTree = true).assertCountEquals(0)
            assertNoForbiddenWording()
        }
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h2400dp-xhdpi")
    fun donutHoleScopingRecomposesOnlyChangedDecisionCardAndSkipsSiblingAndHeader() {
        val option = RoomOwnerCardOption("opt-1", RoomCardActionKind.START_CODING_NEW_BRANCH, "새 브랜치")
        val cardA = RoomOwnerCard(
            cardId = "c-a", kind = RoomOwnerCardKind.ACTION_PROPOSAL, status = RoomOwnerCardStatus.PENDING,
            options = persistentListOf(option),
            evidence = DecisionCardEvidence(
                recommendation = DecisionRecommendation("opt-1", "초기 사유", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "a.rs", line = 1))),
            ),
        )
        val cardB = RoomOwnerCard(
            cardId = "c-b", kind = RoomOwnerCardKind.ACTION_PROPOSAL, status = RoomOwnerCardStatus.PENDING,
            options = persistentListOf(option),
            evidence = DecisionCardEvidence(
                recommendation = DecisionRecommendation("opt-1", "형제 사유", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "b.rs", line = 2))),
            ),
        )
        val gen1 = GenUiGateResult.Allowed(
            id = "g-1", botDisplayName = "봇1", kind = GenUiAllowedKind.SELECT_LIST, title = "카드 1",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption("a", "선택 1")),
                recommendation = DecisionRecommendation("a", "근거 1", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "g1.rs", line = 1))),
            ),
        )
        val gen2 = GenUiGateResult.Allowed(
            id = "g-2", botDisplayName = "봇2", kind = GenUiAllowedKind.SELECT_LIST, title = "카드 2",
            payload = GenUiPayload(
                options = persistentListOf(GenUiSelectOption("a", "선택 2")),
                recommendation = DecisionRecommendation("a", "근거 2", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "g2.rs", line = 2))),
            ),
        )

        val roomCardsState = mutableStateOf<ImmutableList<RoomOwnerCard>>(persistentListOf(cardA, cardB))
        val genBlocksState = mutableStateOf<ImmutableList<GenUiGateResult.Allowed>>(persistentListOf(gen1, gen2))
        val nowMsState = mutableLongStateOf(1_000L)
        var headerCount = 0
        val roomCounts = mutableMapOf<String, Int>()
        val genCounts = mutableMapOf<String, Int>()

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                DonutHoleDecisionFeed(
                    headerTitle = "결정 카드 피드",
                    roomCardsState = roomCardsState,
                    genBlocksState = genBlocksState,
                    nowMsState = nowMsState,
                    onHeaderComposed = { headerCount++ },
                    onRoomCardComposed = { id -> roomCounts[id] = (roomCounts[id] ?: 0) + 1 },
                    onGenUiComposed = { id -> genCounts[id] = (genCounts[id] ?: 0) + 1 },
                )
            }
        }
        composeRule.waitForIdle()
        assertEquals(1, headerCount)
        assertEquals(1, roomCounts["c-a"])
        assertEquals(1, roomCounts["c-b"])
        assertEquals(1, genCounts["g-1"])
        assertEquals(1, genCounts["g-2"])

        roomCardsState.value = persistentListOf(
            cardA.copy(
                evidence = cardA.evidence.copy(
                    recommendation = DecisionRecommendation("opt-1", "변경된 사유", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "a.rs", line = 9))),
                ),
            ),
            cardB.copy(evidence = cardB.evidence.copy()),
        )
        composeRule.waitForIdle()
        assertEquals(2, roomCounts["c-a"])
        assertEquals(1, roomCounts["c-b"])
        assertEquals(1, headerCount)
        assertEquals(1, genCounts["g-1"])
        assertEquals(1, genCounts["g-2"])

        nowMsState.longValue = 2_000L
        composeRule.waitForIdle()
        assertEquals(2, roomCounts["c-a"])
        assertEquals(1, roomCounts["c-b"])
        assertEquals(1, headerCount)

        genBlocksState.value = persistentListOf(
            gen1.copy(
                payload = gen1.payload.copy(
                    recommendation = DecisionRecommendation("a", "수정된 근거 1", persistentListOf(DecisionEvidenceItem(kind = "file_line", path = "g1.rs", line = 7))),
                ),
            ),
            gen2.copy(payload = gen2.payload.copy()),
        )
        composeRule.waitForIdle()
        assertEquals(2, genCounts["g-1"])
        assertEquals(1, genCounts["g-2"])
        assertEquals(1, headerCount)
        assertEquals(1, roomCounts["c-b"])
    }
}

@Composable
private fun DonutHoleDecisionFeed(
    headerTitle: String,
    roomCardsState: State<ImmutableList<RoomOwnerCard>>,
    genBlocksState: State<ImmutableList<GenUiGateResult.Allowed>>,
    nowMsState: State<Long>,
    onHeaderComposed: () -> Unit,
    onRoomCardComposed: (String) -> Unit,
    onGenUiComposed: (String) -> Unit,
) {
    Column(Modifier.width(360.dp).height(1600.dp)) {
        CountedFeedHeader(headerTitle, onHeaderComposed)
        DonutHoleDecisionList(roomCardsState, genBlocksState, nowMsState, onRoomCardComposed, onGenUiComposed)
    }
}

@Composable
private fun CountedFeedHeader(title: String, onComposed: () -> Unit) {
    SideEffect { onComposed() }
    Text(title)
}

@Composable
private fun DonutHoleDecisionList(
    roomCardsState: State<ImmutableList<RoomOwnerCard>>,
    genBlocksState: State<ImmutableList<GenUiGateResult.Allowed>>,
    nowMsState: State<Long>,
    onRoomCardComposed: (String) -> Unit,
    onGenUiComposed: (String) -> Unit,
) {
    val roomCards = roomCardsState.value
    val genBlocks = genBlocksState.value
    val nowMs = nowMsState.value
    LazyColumn(Modifier.fillMaxWidth().height(1500.dp)) {
        items(items = roomCards, key = { "rcard-" + it.cardId }, contentType = { "rcard-" + it.kind.wire }) { card ->
            val onComposed = remember(card.cardId, onRoomCardComposed) { { onRoomCardComposed(card.cardId) } }
            CountedRoomOwnerCardItem(card, card.effectiveStatus(nowMs), onComposed)
        }
        items(items = genBlocks, key = { "gen-" + it.id }, contentType = { "genui-allowed" }) { block ->
            val onComposed = remember(block.id, onGenUiComposed) { { onGenUiComposed(block.id) } }
            CountedGenUiCardItem(block, onComposed)
        }
    }
}

@Composable
private fun CountedRoomOwnerCardItem(
    card: RoomOwnerCard,
    effectiveStatus: RoomOwnerCardStatus,
    onComposed: () -> Unit,
) {
    SideEffect { onComposed() }
    val noop = remember { {} }
    val noopCommit = remember { { _: RoomOwnerCardOption -> } }
    RoomOwnerCardView(card, "설계 봇", effectiveStatus, true, true, false, false, false, noop, noopCommit, noop)
}

@Composable
private fun CountedGenUiCardItem(
    result: GenUiGateResult.Allowed,
    onComposed: () -> Unit,
) {
    SideEffect { onComposed() }
    GenUiFrame(result)
}
