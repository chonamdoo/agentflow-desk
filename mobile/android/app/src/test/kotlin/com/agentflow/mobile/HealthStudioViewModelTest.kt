package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotHealthEntry
import com.agentflow.mobile.core.model.BotHealthStatus
import com.agentflow.mobile.core.model.BotSkillHealthSummary
import com.agentflow.mobile.core.model.BotSkillHealthTotals
import com.agentflow.mobile.core.model.CreateOncallReproPlanDraft
import com.agentflow.mobile.core.model.HealthWindowOption
import com.agentflow.mobile.core.model.HillClimbRunsReport
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IncidentSeverity
import com.agentflow.mobile.core.model.OncallReproPlan
import com.agentflow.mobile.core.model.OncallReproRunsReport
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ParsedIncidentSignals
import com.agentflow.mobile.core.model.ReproApprovalStatus
import com.agentflow.mobile.core.model.ReproEvidenceReceipt
import com.agentflow.mobile.core.model.ReproSurface
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HealthStudioException
import com.agentflow.mobile.domain.repository.HealthStudioFailureKind
import com.agentflow.mobile.domain.repository.HealthStudioRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.ui.screens.formatLiftPoints
import com.agentflow.mobile.ui.screens.formatPercent
import com.agentflow.mobile.ui.screens.formatScorePercent
import com.agentflow.mobile.ui.screens.formatSkillVersion
import com.agentflow.mobile.ui.screens.formatTokenCount
import com.agentflow.mobile.ui.screens.formatUsd
import com.agentflow.mobile.viewmodel.HealthStudioTab
import com.agentflow.mobile.viewmodel.HealthStudioViewModel
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class HealthStudioViewModelTest {

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun hostProfile(id: String = "host-1", scope: String = "mobile:standard") = HostProfile(
        id = id,
        displayName = "afdesk",
        baseUrl = "https://afdesk.tail.ts.net",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        scope = scope,
        isActive = true,
    )

    private fun fakeHostRepo(profile: HostProfile? = hostProfile()): HostConnectionRepository =
        object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOfNotNull(profile))
            override val activeProfile = MutableStateFlow(profile)
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }

    private fun sampleSummary(days: Int) = BotSkillHealthSummary(
        schemaVersion = "bot-skill-health/1",
        generatedAt = "2026-12-03T08:00:00Z",
        windowDays = days,
        bundledSkillCount = 10,
        summary = BotSkillHealthTotals(
            windowDays = days,
            totalBots = 1,
            healthyBots = 1,
            degradedBots = 0,
            failingBots = 0,
            idleBots = 0,
            totalPinnedSkills = 2,
            openOrphanedMessages = 0L,
            overallCacheHitRatio = 0.5,
        ),
        bots = listOf(
            BotHealthEntry(
                botId = "bot-$days",
                slug = "bot-$days",
                displayName = "봇 $days",
                state = "active",
                pinnedSkillCount = 2,
                totalAssistantMessages = 10,
                doneCount = 10,
                failedCount = 0,
                openCount = 0,
                successRate = 1.0,
                usageTurns = 5,
                inputTokens = 1000,
                cacheReadTokens = 1000,
                cacheWriteTokens = 0,
                cacheHitRatio = 0.5,
                estimatedCostUsd = 0.05,
                healthStatus = BotHealthStatus.HEALTHY,
            ),
        ),
        skills = emptyList(),
    )

    private fun samplePlan(planId: String = "plan-1") = OncallReproPlan(
        schemaVersion = "oncall-repro/1",
        planId = planId,
        createdAt = "2026-12-03T08:00:00Z",
        updatedAt = "2026-12-03T08:00:00Z",
        title = "봇 응답 503",
        incidentSummary = "요약",
        surface = ReproSurface.ANDROID,
        severity = IncidentSeverity.HIGH,
        baselineRef = "HEAD~1",
        targetRef = "main",
        affectedRoute = "/bots",
        targetUrl = null,
        executionMode = "read_only_sandbox",
        approvalStatus = ReproApprovalStatus.AWAITING_OWNER_APPROVAL,
        decisionActor = null,
        decisionReason = null,
        decidedAt = null,
        signals = ParsedIncidentSignals(
            httpStatuses = listOf(503),
            errorClasses = emptyList(),
            routes = listOf("/bots"),
            selectors = emptyList(),
            candidateRefs = emptyList(),
            featureMapJourneys = emptyList(),
        ),
        steps = emptyList(),
        evidenceReceipt = ReproEvidenceReceipt(
            specSha256 = "abc123",
            redactionApplied = true,
            redactedFieldCount = 1,
            paidLlmCalls = 0,
            autoMutate = false,
            notAfRunDone = true,
            verifiedScope = listOf("redaction"),
            unverifiedScope = listOf("sandbox_run"),
        ),
    )

    @Test
    fun monotonicGenerationGuardDropsStaleHealthWindowResponse() = runTest(mainDispatcher) {
        val gate7d = CompletableDeferred<Result<BotSkillHealthSummary>>()
        val gate30d = CompletableDeferred<Result<BotSkillHealthSummary>>()
        val requestedDays = mutableListOf<Int>()

        val repo = object : HealthStudioRepository {
            override suspend fun fetchBotSkillHealthSummary(days: Int): Result<BotSkillHealthSummary> {
                requestedDays += days
                return if (days == 7) gate7d.await() else gate30d.await()
            }
            override suspend fun fetchOncallReproRuns(limit: Int) = Result.success(
                OncallReproRunsReport("oncall-repro/1", "", 0, 0, 0, 0, emptyList()),
            )
            override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft) =
                Result.success(samplePlan())
            override suspend fun fetchHillClimbRuns(limit: Int) = Result.success(
                HillClimbRunsReport("hill-climb-summary/1", "", 3, true, 0, 0, 0, emptyList()),
            )
        }

        val vm = HealthStudioViewModel(fakeHostRepo(), repo)
        vm.loadHealthSummary(HealthWindowOption.DAYS_7)
        runCurrent()

        vm.selectWindow(HealthWindowOption.DAYS_30)
        runCurrent()

        gate30d.complete(Result.success(sampleSummary(30)))
        runCurrent()

        gate7d.complete(Result.success(sampleSummary(7)))
        runCurrent()

        assertEquals(listOf(7, 30), requestedDays)
        assertEquals(HealthWindowOption.DAYS_30, vm.state.value.selectedWindow)
        val loaded = vm.state.value.healthSummary as Loadable.Loaded
        assertEquals(30, loaded.value.windowDays)
        assertEquals("bot-30", loaded.value.bots.single().botId)
    }

    @Test
    fun draftSubmissionValidatesLocallyThenCreatesPlanAndReloadsRuns() = runTest(mainDispatcher) {
        val createdDrafts = mutableListOf<CreateOncallReproPlanDraft>()
        var reproFetches = 0

        val repo = object : HealthStudioRepository {
            override suspend fun fetchBotSkillHealthSummary(days: Int) = Result.success(sampleSummary(days))
            override suspend fun fetchOncallReproRuns(limit: Int): Result<OncallReproRunsReport> {
                reproFetches++
                val plan = samplePlan("plan-created")
                return Result.success(
                    OncallReproRunsReport("oncall-repro/1", "", 1, 1, 0, 0, listOf(plan)),
                )
            }
            override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft): Result<OncallReproPlan> {
                createdDrafts += draft
                return Result.success(samplePlan("plan-created"))
            }
            override suspend fun fetchHillClimbRuns(limit: Int) = Result.success(
                HillClimbRunsReport("hill-climb-summary/1", "", 3, true, 0, 0, 0, emptyList()),
            )
        }

        val vm = HealthStudioViewModel(fakeHostRepo(), repo)
        vm.submitReproPlan()
        runCurrent()
        assertNotNull(vm.state.value.form.validationError)
        assertTrue(createdDrafts.isEmpty())

        vm.updateTitle("503 응답")
        vm.updateBaselineRef("-badref")
        vm.submitReproPlan()
        runCurrent()
        assertNotNull(vm.state.value.form.validationError)
        assertTrue(createdDrafts.isEmpty())

        vm.updateBaselineRef("HEAD~1")
        vm.updateTargetRef("main")
        vm.updateSurface(ReproSurface.ANDROID)
        vm.updateIncidentSummary("상태 화면 로드 실패")
        vm.updateErrorLog("HTTP 503")
        vm.submitReproPlan()
        runCurrent()

        assertEquals(1, createdDrafts.size)
        assertEquals(ReproSurface.ANDROID, createdDrafts.single().surface)
        assertNull(vm.state.value.form.validationError)
        assertNull(vm.state.value.form.submitError)
        assertEquals("", vm.state.value.form.title)
        assertEquals("plan-created", vm.state.value.selectedReproPlanId)
        assertEquals(1, reproFetches)
    }

    @Test
    fun handlesCapabilityUnavailableAndReadOnlyScopeFailClosed() = runTest(mainDispatcher) {
        var createCalled = false
        val repo = object : HealthStudioRepository {
            override suspend fun fetchBotSkillHealthSummary(days: Int) = Result.success(sampleSummary(days))
            override suspend fun fetchOncallReproRuns(limit: Int) = Result.failure<OncallReproRunsReport>(
                HealthStudioException(
                    kind = HealthStudioFailureKind.CAPABILITY_UNAVAILABLE,
                    code = "capability_unavailable",
                    httpStatus = 503,
                    message = "현재 호스트에서 문제 재현 기능이 꺼져 있습니다.",
                ),
            )
            override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft): Result<OncallReproPlan> {
                createCalled = true
                return Result.success(samplePlan())
            }
            override suspend fun fetchHillClimbRuns(limit: Int) = Result.success(
                HillClimbRunsReport("hill-climb-summary/1", "", 3, true, 0, 0, 0, emptyList()),
            )
        }

        val vmStandard = HealthStudioViewModel(fakeHostRepo(hostProfile(scope = "mobile:standard")), repo)
        vmStandard.loadReproRuns()
        runCurrent()
        assertTrue(vmStandard.state.value.reproCapabilityUnavailable)
        assertFalse(vmStandard.state.value.canCreateReproPlan)

        vmStandard.updateTitle("장애")
        vmStandard.submitReproPlan()
        runCurrent()
        assertFalse(createCalled)

        val vmReadOnly = HealthStudioViewModel(fakeHostRepo(hostProfile(scope = "mobile:readonly")), repo)
        assertTrue(vmReadOnly.state.value.isReadOnlyScope)
        assertFalse(vmReadOnly.state.value.canCreateReproPlan)
        vmReadOnly.updateTitle("장애")
        vmReadOnly.submitReproPlan()
        runCurrent()
        assertTrue(vmReadOnly.state.value.reproReadOnlyBlocked)
        assertFalse(createCalled)
    }

    @Test
    fun resetsLoadedStateAndDropsInFlightResponseWhenActiveHostSwitches() = runTest(mainDispatcher) {
        val hostFlow = MutableStateFlow<HostProfile?>(hostProfile(id = "host-a"))
        val gateHostA = CompletableDeferred<Result<BotSkillHealthSummary>>()
        val hostRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(hostProfile(id = "host-a"), hostProfile(id = "host-b")))
            override val activeProfile = hostFlow
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }
        val repo = object : HealthStudioRepository {
            override suspend fun fetchBotSkillHealthSummary(days: Int) = gateHostA.await()
            override suspend fun fetchOncallReproRuns(limit: Int) = Result.success(
                OncallReproRunsReport("oncall-repro/1", "", 0, 0, 0, 0, emptyList()),
            )
            override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft) =
                Result.success(samplePlan())
            override suspend fun fetchHillClimbRuns(limit: Int) = Result.success(
                HillClimbRunsReport("hill-climb-summary/1", "", 3, true, 0, 0, 0, emptyList()),
            )
        }

        val vm = HealthStudioViewModel(hostRepo, repo)
        vm.loadHealthSummary()
        runCurrent()
        assertEquals(Loadable.Loading, vm.state.value.healthSummary)

        hostFlow.value = hostProfile(id = "host-b", scope = "mobile:readonly")
        runCurrent()

        gateHostA.complete(Result.success(sampleSummary(7)))
        runCurrent()

        assertEquals(Loadable.Idle, vm.state.value.healthSummary)
        assertTrue(vm.state.value.isReadOnlyScope)
    }

    @Test
    fun loadAllSkipsDuplicateCallsWhileAlreadyLoadingAndClearsReadOnlyFlagOnScopeUpgrade() = runTest(mainDispatcher) {
        val hostFlow = MutableStateFlow<HostProfile?>(hostProfile(id = "host-1", scope = "mobile:readonly"))
        val hostRepo = object : HostConnectionRepository {
            override val profiles = MutableStateFlow(listOf(hostProfile(id = "host-1", scope = "mobile:readonly")))
            override val activeProfile = hostFlow
            override val vpnState = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
                Result.failure<HostProfile>(UnsupportedOperationException())
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(true)
            override suspend fun activeBearerToken(): String = "tok"
            override suspend fun signOutActiveDevice() = Result.success(Unit)
            override suspend fun previewHost(baseUrl: String) = HostPreview()
        }
        val gate = CompletableDeferred<Result<BotSkillHealthSummary>>()
        var healthFetches = 0
        val repo = object : HealthStudioRepository {
            override suspend fun fetchBotSkillHealthSummary(days: Int): Result<BotSkillHealthSummary> {
                healthFetches++
                return gate.await()
            }
            override suspend fun fetchOncallReproRuns(limit: Int) = Result.success(
                OncallReproRunsReport("oncall-repro/1", "", 0, 0, 0, 0, emptyList()),
            )
            override suspend fun createOncallReproPlan(draft: CreateOncallReproPlanDraft) =
                Result.success(samplePlan())
            override suspend fun fetchHillClimbRuns(limit: Int) = Result.success(
                HillClimbRunsReport("hill-climb-summary/1", "", 3, true, 0, 0, 0, emptyList()),
            )
        }

        val vm = HealthStudioViewModel(hostRepo, repo)
        vm.loadAll()
        vm.loadAll()
        runCurrent()
        assertEquals(1, healthFetches)

        gate.complete(Result.success(sampleSummary(7)))
        runCurrent()

        vm.updateTitle("읽기 전용 시도")
        vm.submitReproPlan()
        runCurrent()
        assertTrue(vm.state.value.reproReadOnlyBlocked)
        assertNotNull(vm.state.value.form.submitError)

        hostFlow.value = hostProfile(id = "host-1", scope = "mobile:standard")
        runCurrent()
        assertFalse(vm.state.value.reproReadOnlyBlocked)
        assertNull(vm.state.value.form.submitError)
        assertTrue(vm.state.value.canCreateReproPlan)
    }

    @Test
    fun formatsMetricsConsistently() {
        assertEquals("—", formatPercent(null))
        assertEquals("75%", formatPercent(0.75))
        assertEquals("62.5%", formatPercent(0.625))
        assertEquals("86.0%", formatScorePercent(0.86))
        assertEquals("+14.0%p", formatLiftPoints(0.14))
        assertEquals("-3.5%p", formatLiftPoints(-0.035))
        assertEquals("$0.00", formatUsd(0.0))
        assertEquals("$0.0042", formatUsd(0.0042))
        assertEquals("$1.25", formatUsd(1.25))
        assertEquals("0", formatTokenCount(0L))
        assertEquals("4.5K", formatTokenCount(4_500L))
        assertEquals("1.2M", formatTokenCount(1_200_000L))
        assertEquals("고정 버전", formatSkillVersion("pinned"))
        assertEquals("고정 버전", formatSkillVersion("  "))
        assertEquals("v1.2.0", formatSkillVersion("1.2.0"))
        assertEquals("v2.0", formatSkillVersion("v2.0"))
    }

    @Test
    fun usesPlainKoreanTabLabelsPerAdr0003() {
        assertEquals(
            listOf("봇·스킬 상태", "문제 재현", "스킬 자동 개선"),
            HealthStudioTab.entries.map { it.labelKo },
        )
    }

    @Test
    fun androidScreenSourcesContainZeroForbiddenLiteralTranslations() {
        val candidates = listOf(
            File("src/main/kotlin/com/agentflow/mobile/ui/screens"),
            File("app/src/main/kotlin/com/agentflow/mobile/ui/screens"),
            File("mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens"),
        )
        val screensDir = candidates.firstOrNull { it.isDirectory }
        assertNotNull("Android screens directory must exist", screensDir)

        val targetFiles = listOf(
            "HealthStudioScreen.kt",
            "SettingsScreens.kt",
            "ThreadsScreens.kt",
        )
        val forbiddenTerms = listOf(
            listOf("건강", "스튜디오").joinToString(" "),
            "온콜 자동 재현",
            "유계 힐클라이밍",
            "단조 향상",
            "릴리스 핀",
            "봉인된 벤치마크",
            "하드 캡",
        )

        for (fileName in targetFiles) {
            val file = File(screensDir!!, fileName)
            assertTrue("Expected screen source file to exist: ${file.path}", file.isFile)
            val content = file.readText()
            for (term in forbiddenTerms) {
                assertFalse(
                    "$fileName must not contain forbidden literal translation '$term'",
                    content.contains(term),
                )
            }
        }
    }
}
