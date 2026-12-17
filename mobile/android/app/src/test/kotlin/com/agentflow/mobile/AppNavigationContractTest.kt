package com.agentflow.mobile

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ApprovalMode
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotHealthStatus
import com.agentflow.mobile.core.model.BriefingSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HealthWindowOption
import com.agentflow.mobile.core.model.HillClimbVerdict
import com.agentflow.mobile.core.model.IncidentSeverity
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.ReproApprovalStatus
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.navigation.AppDestination
import com.agentflow.mobile.navigation.MobileShortcut
import com.agentflow.mobile.navigation.TopLevelTab
import com.agentflow.mobile.ui.buildTopLevelTabSpecs
import com.agentflow.mobile.ui.mobileDockTabs
import com.agentflow.mobile.viewmodel.BotHealthFilter
import com.agentflow.mobile.viewmodel.HealthStudioTab
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class AppNavigationContractTest {

    private val forbiddenInternalJargonPatterns = listOf(
        Regex("\\borchestrator\\b", RegexOption.IGNORE_CASE),
        Regex("오케스트레이터"),
        Regex("\\bPM\\b"),
        Regex("\\baf\\b", RegexOption.IGNORE_CASE),
        Regex("af\\s+abort", RegexOption.IGNORE_CASE),
        Regex("run\\.done", RegexOption.IGNORE_CASE),
        Regex("\\bL[0-3]\\b"),
        Regex("codeden", RegexOption.IGNORE_CASE),
        Regex("no_git_sha", RegexOption.IGNORE_CASE),
        Regex("SOUL\\s+SHA-256", RegexOption.IGNORE_CASE),
        Regex("scope\\.grade", RegexOption.IGNORE_CASE),
    )

    private val forbiddenExternalBrandPatterns = listOf(
        "orca",
        "rakazo",
        "hermes",
        "openclaw",
        "nanoclaw",
        "goose",
        "paseo",
    ).map { Regex("\\b$it\\b", RegexOption.IGNORE_CASE) }

    @Test
    fun serializesTypedNavigation3KeysRoundTrip() {
        val keys: List<AppDestination> = listOf(
            AppDestination.Home,
            AppDestination.Search,
            AppDestination.Approvals,
            AppDestination.Projects,
            AppDestination.Bots,
            AppDestination.BotThread(botId = "bot-research"),
            AppDestination.EvidenceDetail(runId = "run_40a1"),
            AppDestination.ProjectSession(sessionId = "sess_1", projectName = "agentflow-desk"),
            AppDestination.Approval(approvalId = "appr-1"),
            AppDestination.GlobalHalt,
            AppDestination.BotCatalog,
            AppDestination.HealthStudio,
            AppDestination.QaList,
            AppDestination.QaDetail(afRun = "run_91c4", requestId = "req-1", attempt = 2, platform = "android"),
            AppDestination.HostModeDetail,
            AppDestination.StopHandoff(runId = "run_91c4", exitCode = 75),
            AppDestination.AppUpdates,
        )
        (keys + MobileShortcut.entries.map { AppDestination.Shortcut(it) }).forEach { key ->
            val encoded = Json.encodeToString(AppDestination.serializer(), key)
            assertEquals(key, Json.decodeFromString(AppDestination.serializer(), encoded))
        }
    }

    @Test
    fun compactDockKeepsThreeDestinationsAndOnlyBadgesApprovals() {
        val tabs = buildTopLevelTabSpecs(3)
        assertEquals(listOf("홈", "확인", "프로젝트"), tabs.map { it.label })
        assertEquals(listOf(0, 3, 0), tabs.map { it.badgeCount })
        assertEquals(listOf(AppDestination.Home, AppDestination.Approvals, AppDestination.Projects), mobileDockTabs.map { it.destination })
        assertEquals(tabs.map { it.label }, mobileDockTabs.map { it.labelKo })
    }

    @Test
    fun hasExactlyFourAdr0005TabsInCanonicalOrder() {
        assertEquals(listOf("홈", "확인", "프로젝트", "봇"), TopLevelTab.entries.map { it.labelKo })
        assertEquals(
            listOf(
                AppDestination.Home,
                AppDestination.Approvals,
                AppDestination.Projects,
                AppDestination.Bots,
            ),
            TopLevelTab.entries.map { it.destination },
        )
    }

    @Test
    fun primaryUiLabelsAndStateMappersContainZeroForbiddenJargonOrExternalBrands() {
        val sampleCards = listOf(
            BoardCard("1", "결제 확인", "5분 뒤 만료", CardState.NEEDS_YOU, WaitingKind.HUMAN),
            BoardCard("2", "PR 머지", "agentflow-desk", CardState.READY_TO_MERGE, WaitingKind.CI),
            BoardCard("3", "재시도 대기", "재시도 예정 12:30 · 1회 재시도", CardState.WORKING, WaitingKind.PROVIDER_BACKOFF),
        )
        val primaryStrings = buildList {
            addAll(TopLevelTab.entries.map { it.labelKo })
            addAll(CardState.entries.map { it.labelKo })
            addAll(BotCharacterState.entries.map { it.labelKo })
            addAll(WaitingKind.entries.map { it.labelKo })
            addAll(BoardFilter.entries.map { it.labelKo })
            addAll(ActionClass.entries.map { it.kindLabelKo })
            addAll(ApprovalMode.entries.map { it.labelKo })
            addAll(ApprovalMode.entries.map { it.descriptionKo })
            add(PrimaryUiLabels.VERIFIED_DONE)
            add(PrimaryUiLabels.READY_TO_MERGE)
            add(PrimaryUiLabels.PENDING_VERIFICATION)
            add(PrimaryUiLabels.OPEN_REPORT)
            add(PrimaryUiLabels.NEEDS_CONFIRMATION)
            add(PrimaryUiLabels.APPROVAL_MODES_SUMMARY)
            add(PrimaryUiLabels.verificationLabel(true))
            add(PrimaryUiLabels.verificationLabel(false))
            add(PrimaryUiLabels.verificationLabel(null))
            listOf("approve", "reject", "merge", "retry", "pause", "abort", "open_report", "other").forEach {
                add(PrimaryUiLabels.actionOpLabelKo(it))
            }
            listOf("approval", "question", "conflict", "pr_review", "run_failed", "attach_failed", "attach_stalled", "cleanup_failed", "other").forEach {
                add(PrimaryUiLabels.notificationKindLabelKo(it))
            }
            listOf(
                "worker",
                "coordinator",
                "coding_coordinator",
                "codebase-gardener",
                "codebase_gardener",
                "research",
                "finance",
                "ops",
            ).forEach {
                add(PrimaryUiLabels.botRoleLabelKo(it))
            }
            assertEquals("코드 정원사", PrimaryUiLabels.botRoleLabelKo("codebase-gardener"))
            assertEquals("코드 정원사", PrimaryUiLabels.botRoleLabelKo("codebase_gardener"))
            listOf("mobile:standard", "mobile:readonly").forEach {
                val localized = PrimaryUiLabels.mobileScopeLabelKo(it)
                assertFalse("Raw wire scope leaked: $localized", localized.contains("mobile:"))
                add(localized)
            }
            add(BoardProjection.ongoingText(working = 2, needsYou = 1))
            addAll(BriefingSummary.lines(sampleCards, emptyList(), nowMs = 0L))
            add(RoomSummary("r1", "주간 리뷰", "coordinator", 3, 1, 4, "running").detailLine)
            add(RoomSummary("r2", "기획 논의", "roundtable", 2, 0, 4, "idle").detailLine)
            addAll(HealthStudioTab.entries.map { it.labelKo })
            addAll(HealthWindowOption.entries.map { it.labelKo })
            addAll(BotHealthFilter.entries.map { it.labelKo })
            addAll(BotHealthStatus.entries.map { it.labelKo })
            addAll(ReproSurface.entries.map { it.labelKo })
            addAll(IncidentSeverity.entries.map { it.labelKo })
            addAll(ReproApprovalStatus.entries.map { it.labelKo })
            addAll(HillClimbVerdict.entries.map { it.labelKo })
        }

        primaryStrings.forEach { text ->
            forbiddenInternalJargonPatterns.forEach { pattern ->
                assertFalse(
                    "Forbidden internal jargon (${pattern.pattern}) leaked into primary UI string: '$text'",
                    pattern.containsMatchIn(text),
                )
            }
            forbiddenExternalBrandPatterns.forEach { pattern ->
                assertFalse(
                    "Forbidden external brand (${pattern.pattern}) leaked into primary UI string: '$text'",
                    pattern.containsMatchIn(text),
                )
            }
        }
    }

    @Test
    fun exposesAdr0005CanonicalKoreanLabels() {
        assertEquals("완료·검증됨", PrimaryUiLabels.verificationLabel(true))
        assertEquals("변경 검증 대기", PrimaryUiLabels.verificationLabel(false))
        assertEquals("변경 검증 대기", PrimaryUiLabels.verificationLabel(null))
        assertEquals("머지 준비", CardState.READY_TO_MERGE.labelKo)
        assertEquals("사람 승인", CardState.NEEDS_YOU.labelKo)
        assertEquals("일시정지", CardState.PAUSED.labelKo)
        assertEquals("쉬는 중", CardState.IDLE.labelKo)
        assertEquals("전체 정지", com.agentflow.mobile.core.model.BotCharacterState.ESTOPPED.labelKo)
        assertEquals("보고서 열기", PrimaryUiLabels.actionOpLabelKo("open_report"))
        assertEquals("매번 확인 / 위험할 때만 확인 / 바로 실행", PrimaryUiLabels.APPROVAL_MODES_SUMMARY)
        assertEquals("작업 맡기기", ActionClass.AF_DELEGATE.kindLabelKo)
        assertEquals("승인·검토", PrimaryUiLabels.mobileScopeLabelKo("mobile:standard"))
        assertEquals("보기만", PrimaryUiLabels.mobileScopeLabelKo("mobile:readonly"))
    }
}
