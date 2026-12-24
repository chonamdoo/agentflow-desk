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
import com.agentflow.mobile.ui.screens.RoomOwnerCardView
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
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
