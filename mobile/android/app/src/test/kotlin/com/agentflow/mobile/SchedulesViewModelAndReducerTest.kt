package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
import com.agentflow.mobile.core.model.SchedulePreviewException
import com.agentflow.mobile.core.model.SchedulePreviewFailureKind
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewResult
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.viewmodel.SchedulesViewModel
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class SchedulesViewModelAndReducerTest {
    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun botLiveReducerClearsBusyRoutineIdsAndTracksSavingState() {
        val started = BotLiveReducer.reduce(
            BotLiveUiState(),
            BotLiveUiIntent.RoutineToggleStarted("rt-1"),
        ).state
        assertTrue("rt-1" in started.busyRoutineIds)

        val finished = BotLiveReducer.reduce(
            started,
            BotLiveUiIntent.RoutineActionFinished("rt-1"),
        ).state
        assertTrue(finished.busyRoutineIds.isEmpty())

        val saving = BotLiveReducer.reduce(finished, BotLiveUiIntent.RoutineSaveStarted).state
        assertTrue(saving.isSavingRoutine)
        val saved = BotLiveReducer.reduce(saving, BotLiveUiIntent.RoutineSaveFinished).state
        assertFalse(saved.isSavingRoutine)
    }

    @Test
    fun schedulesViewModelReparsesEditedTextAndHonorsManualDeepDrillOffToggle() = runTest {
        val parsedTexts = mutableListOf<String>()
        var submittedSpec: RoutineWriteSpec? = null
        val repo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) =
                Result.failure<com.agentflow.mobile.core.model.BotDetailSummary>(UnsupportedOperationException())
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) =
                Result.failure<com.agentflow.mobile.core.model.BotSummary>(UnsupportedOperationException())
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                Result.failure<BotRoutineSummary>(UnsupportedOperationException())
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                Result.failure<com.agentflow.mobile.core.model.WorkflowRunSummary>(UnsupportedOperationException())
            override suspend fun loadTemplates() =
                Result.failure<Pair<List<com.agentflow.mobile.core.model.BotTemplateCategory>, List<com.agentflow.mobile.core.model.BotTemplateSummary>>>(UnsupportedOperationException())
            override suspend fun loadConnectors() =
                Result.failure<List<com.agentflow.mobile.core.model.ConnectorHealthSummary>>(UnsupportedOperationException())
            override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int) =
                Result.success(ScheduleCalendarSnapshot(timezone = "Asia/Seoul", routines = persistentListOf()))
            override suspend fun parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int): Result<ParsedScheduleDraft> {
                parsedTexts += text
                return Result.success(
                    ParsedScheduleDraft(
                        title = text,
                        promptMd = text,
                        scheduleMode = "daily",
                        timeOfDay = "22:00",
                        cron = "0 22 * * *",
                        deepDrill = text.contains("딥드릴"),
                        scheduleSummary = "매일 22:00",
                    ),
                )
            }
            override suspend fun createRoutine(botId: String, spec: RoutineWriteSpec): Result<BotRoutineSummary> {
                submittedSpec = spec
                return Result.success(BotRoutineSummary(routineId = "rt-new", botId = botId, title = spec.title))
            }
        }

        val vm = SchedulesViewModel(repo)
        vm.updateQuickInput("매일 밤 10시 딥드릴로 초안 점검")
        vm.parseQuickInput()
        advanceUntilIdle()
        assertTrue(vm.state.value.quickDeepDrill)

        vm.updateQuickInput("매일 밤 10시 딥드릴로 수정된 점검")
        assertNull(vm.state.value.parsedDraft)
        vm.setQuickDeepDrill(false)
        assertFalse(vm.state.value.quickDeepDrill)

        vm.submitQuickCreate("bot-1")
        advanceUntilIdle()

        assertEquals(2, parsedTexts.size)
        assertEquals("매일 밤 10시 딥드릴로 수정된 점검", submittedSpec?.title)
        assertEquals(false, submittedSpec?.deepDrill)
        assertEquals(true, submittedSpec?.paused)
        assertEquals("local", submittedSpec?.timezoneRule)
        assertEquals(true, submittedSpec?.includeTimezoneRule)
    }

    @Test
    fun createForcesPausedAndFailuresPreserveDraftAndOtherRoutines() = runTest {
        var createdSpec: RoutineWriteSpec? = null
        var shouldFailSave = true
        val first = BotRoutineSummary(
            routineId = "rt-1",
            botId = "b1",
            botName = "요약 봇",
            title = "아침 요약",
            promptMd = "요약해 주세요",
            cron = "0 9 * * *",
            timezone = "Asia/Seoul",
            paused = false,
            state = "enabled",
        )
        val second = BotRoutineSummary(
            routineId = "rt-2",
            botId = "b2",
            botName = "점검 봇",
            title = "저녁 점검",
            promptMd = "점검해 주세요",
            cron = "0 18 * * *",
            timezone = "UTC",
            paused = false,
            state = "enabled",
        )
        val repo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = error("unused")
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = error("unused")
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) = error("unused")
            override suspend fun loadTemplates() = error("unused")
            override suspend fun loadConnectors() = error("unused")
            override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int) =
                Result.success(
                    ScheduleCalendarSnapshot(
                        timezone = "Asia/Seoul",
                        routines = persistentListOf(first, second),
                    ),
                )
            override suspend fun parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int) =
                Result.failure<ParsedScheduleDraft>(IllegalStateException("해석 실패"))
            override suspend fun createRoutine(botId: String, spec: RoutineWriteSpec): Result<BotRoutineSummary> {
                createdSpec = spec
                if (shouldFailSave) return Result.failure(IllegalStateException("권한 없음"))
                return Result.success(BotRoutineSummary(routineId = "rt-new", botId = botId, title = spec.title, paused = spec.paused))
            }
            override suspend fun updateRoutine(botId: String, routineId: String, spec: RoutineWriteSpec): Result<BotRoutineSummary> =
                Result.failure(IllegalStateException("수정 권한 없음"))
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean): Result<BotRoutineSummary> =
                Result.success(
                    BotRoutineSummary(
                        routineId = routineId,
                        botId = botId,
                        title = routineId,
                        paused = paused,
                        state = if (paused) "paused" else "enabled",
                    ),
                )
        }

        val vm = SchedulesViewModel(repo)
        vm.refresh()
        advanceUntilIdle()

        vm.updateQuickInput("매일 9시 점검")
        vm.parseQuickInput()
        advanceUntilIdle()
        assertEquals("매일 9시 점검", vm.state.value.quickInput)
        assertEquals("해석 실패", vm.state.value.parseErrorMessage)

        var doneCalled = false
        vm.createRoutine(
            "b1",
            RoutineWriteSpec(title = "초안", promptMd = "지침", paused = false),
            onDone = { doneCalled = true },
        )
        advanceUntilIdle()
        assertEquals(true, createdSpec?.paused)
        assertEquals("local", createdSpec?.timezoneRule)
        assertFalse(doneCalled)
        assertEquals("권한 없음", vm.state.value.editorErrorMessage)
        assertEquals(1, vm.state.value.editorErrorSeq)

        shouldFailSave = false
        vm.createRoutine(
            "b1",
            RoutineWriteSpec(title = "초안", promptMd = "지침", paused = false),
            onDone = { doneCalled = true },
        )
        advanceUntilIdle()
        assertTrue(doneCalled)
        assertNull(vm.state.value.editorErrorMessage)
        assertEquals("", vm.state.value.quickInput)

        vm.updateRoutine(
            "b1",
            "rt-1",
            RoutineWriteSpec(title = "변경", promptMd = "지침", paused = false),
            onDone = { doneCalled = false },
        )
        advanceUntilIdle()
        assertTrue(doneCalled)
        assertEquals("수정 권한 없음", vm.state.value.editorErrorMessage)
        assertEquals(2, vm.state.value.editorErrorSeq)

        val toggleRepo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = error("unused")
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = error("unused")
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) = error("unused")
            override suspend fun loadTemplates() = error("unused")
            override suspend fun loadConnectors() = error("unused")
            override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int) =
                Result.success(
                    ScheduleCalendarSnapshot(
                        timezone = "Asia/Seoul",
                        routines = persistentListOf(
                            first.copy(paused = true, state = "paused"),
                            second,
                        ),
                    ),
                )
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean): Result<BotRoutineSummary> =
                Result.success(
                    BotRoutineSummary(
                        routineId = routineId,
                        botId = botId,
                        title = routineId,
                        paused = paused,
                        state = if (paused) "paused" else "enabled",
                    ),
                )
        }
        val toggleVm = SchedulesViewModel(toggleRepo)
        toggleVm.refresh()
        advanceUntilIdle()
        toggleVm.toggleRoutinePaused("b1", "rt-1", true)
        advanceUntilIdle()
        val updatedFirst = toggleVm.state.value.routines.first { it.routineId == "rt-1" }
        val untouchedSecond = toggleVm.state.value.routines.first { it.routineId == "rt-2" }
        assertEquals("아침 요약", updatedFirst.title)
        assertEquals("요약해 주세요", updatedFirst.promptMd)
        assertEquals("Asia/Seoul", updatedFirst.timezone)
        assertTrue(updatedFirst.paused)
        assertFalse(untouchedSecond.paused)
        assertEquals("저녁 점검", untouchedSecond.title)
    }

    @Test
    fun staleParseIsDiscardedAndDeleteFailureKeepsDetailOpenWithError() = runTest {
        val firstParseGate = CompletableDeferred<Result<ParsedScheduleDraft>>()
        var failDelete = true
        val repo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = error("unused")
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = error("unused")
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) = error("unused")
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) = error("unused")
            override suspend fun loadTemplates() = error("unused")
            override suspend fun loadConnectors() = error("unused")
            override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int) =
                Result.success(
                    ScheduleCalendarSnapshot(
                        timezone = "Asia/Seoul",
                        routines = persistentListOf(
                            BotRoutineSummary(routineId = "rt-1", botId = "b1", title = "일정 하나"),
                        ),
                    ),
                )
            override suspend fun parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int): Result<ParsedScheduleDraft> =
                firstParseGate.await()
            override suspend fun deleteRoutine(botId: String, routineId: String): Result<Unit> =
                if (failDelete) Result.failure(IllegalStateException("삭제 권한 없음")) else Result.success(Unit)
        }

        val vm = SchedulesViewModel(repo)
        vm.refresh()
        advanceUntilIdle()

        vm.updateQuickInput("오래된 요청")
        vm.parseQuickInput()
        runCurrent()
        vm.updateQuickInput("새 문장")
        firstParseGate.complete(
            Result.success(
                ParsedScheduleDraft(
                    title = "오래된 초안",
                    promptMd = "덮어쓰면 안 됨",
                    scheduleMode = "daily",
                    timeOfDay = "08:00",
                ),
            ),
        )
        advanceUntilIdle()
        assertNull(vm.state.value.parsedDraft)
        assertEquals(0, vm.state.value.parsedDraftVersion)
        assertEquals("새 문장", vm.state.value.quickInput)

        var closed = false
        vm.deleteRoutine("b1", "rt-1") { closed = true }
        advanceUntilIdle()
        assertFalse(closed)
        assertEquals("rt-1", vm.state.value.detailErrorRoutineId)
        assertEquals("삭제 권한 없음", vm.state.value.detailErrorMessage)

        failDelete = false
        vm.deleteRoutine("b1", "rt-1") { closed = true }
        advanceUntilIdle()
        assertTrue(closed)
        assertNull(vm.state.value.detailErrorMessage)
    }

    @Test
    fun overlappingRefreshDiscardsStaleResponseAndRealtimeRefreshesAfterInitialLoad() = runTest {
        val firstGate = CompletableDeferred<Result<ScheduleCalendarSnapshot>>()
        var calls = 0
        val repo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = error("unused")
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = error("unused")
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) = error("unused")
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) = error("unused")
            override suspend fun loadTemplates() = error("unused")
            override suspend fun loadConnectors() = error("unused")
            override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int): Result<ScheduleCalendarSnapshot> {
                calls += 1
                return when (calls) {
                    1 -> firstGate.await()
                    2 -> Result.success(
                        ScheduleCalendarSnapshot(
                            timezone = "Asia/Seoul",
                            routines = persistentListOf(BotRoutineSummary(routineId = "rt-new", botId = "b1", title = "새 예약")),
                        ),
                    )
                    else -> Result.success(
                        ScheduleCalendarSnapshot(
                            timezone = "UTC",
                            routines = persistentListOf(BotRoutineSummary(routineId = "rt-rt", botId = "b1", title = "실시간 예약")),
                        ),
                    )
                }
            }
        }

        val vm = SchedulesViewModel(repo)
        vm.onRealtimeEvent(DeskRealtimeEvent.ScheduleUpdated("routine_updated", "b1", "rt-1", null, 1L))
        advanceUntilIdle()
        assertEquals(0, calls)

        vm.refresh()
        runCurrent()
        vm.refresh()
        firstGate.complete(
            Result.success(
                ScheduleCalendarSnapshot(
                    timezone = "Asia/Seoul",
                    routines = persistentListOf(BotRoutineSummary(routineId = "rt-old", botId = "b1", title = "옛 예약")),
                ),
            ),
        )
        advanceUntilIdle()
        assertEquals(listOf("rt-new"), vm.state.value.routines.map { it.routineId })

        vm.onRealtimeEvent(DeskRealtimeEvent.BotRoutineChanged("b1", "rt-rt", "bot.routine.updated", 2L))
        advanceUntilIdle()
        assertEquals(3, calls)
        assertEquals(listOf("rt-rt"), vm.state.value.routines.map { it.routineId })
    }

    @Test
    fun previewDedupesSameInputDiscardsStaleResponsesAndClearsOnHostChange() = runTest {
        val previewGate1 = CompletableDeferred<Result<SchedulePreviewResult>>()
        val previewGate2 = CompletableDeferred<Result<SchedulePreviewResult>>()
        var previewCalls = 0
        val repo = object : TestBotOperationsRepository {
            override suspend fun loadBotDetail(botId: String) = error("unused")
            override suspend fun toggleBotPaused(botId: String, paused: Boolean) = error("unused")
            override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) = error("unused")
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) = error("unused")
            override suspend fun loadTemplates() = error("unused")
            override suspend fun loadConnectors() = error("unused")
            override suspend fun previewSchedule(request: SchedulePreviewRequest): Result<SchedulePreviewResult> {
                previewCalls += 1
                return when (previewCalls) {
                    1 -> previewGate1.await()
                    2 -> previewGate2.await()
                    else -> Result.failure(
                        SchedulePreviewException(SchedulePreviewFailureKind.UNSUPPORTED, "미지원"),
                    )
                }
            }
        }
        val vm = SchedulesViewModel(repo)
        vm.bindHost("host-a|https://a.example")
        val reqSeoul = SchedulePreviewRequest(timezone = "Asia/Seoul", scheduleMode = "daily", timeOfDay = "09:00")
        val reqKolkata = SchedulePreviewRequest(timezone = "Asia/Kolkata", scheduleMode = "daily", timeOfDay = "09:00")

        vm.requestPreview(reqSeoul, debounceMs = 0L)
        vm.requestPreview(reqSeoul, debounceMs = 0L)
        runCurrent()
        assertEquals(1, previewCalls)

        vm.requestPreview(reqKolkata, debounceMs = 0L)
        runCurrent()
        assertEquals(2, previewCalls)
        assertTrue(vm.state.value.previewState.isLoading)
        assertTrue(vm.state.value.previewState.nextRunsMs.isEmpty())

        previewGate1.complete(
            Result.success(SchedulePreviewResult("local", "Asia/Seoul", persistentListOf(100L))),
        )
        runCurrent()
        assertTrue(vm.state.value.previewState.isLoading)
        assertTrue(vm.state.value.previewState.nextRunsMs.isEmpty())

        previewGate2.complete(
            Result.success(SchedulePreviewResult("local", "Asia/Kolkata", persistentListOf(200L))),
        )
        advanceUntilIdle()
        assertEquals(listOf(200L), vm.state.value.previewState.nextRunsMs)

        vm.requestPreview(reqSeoul, debounceMs = 0L)
        advanceUntilIdle()
        assertTrue(vm.state.value.previewState.isUnsupported)
        assertTrue(vm.state.value.previewState.nextRunsMs.isEmpty())

        vm.bindHost("host-b|https://b.example")
        assertNull(vm.state.value.previewState.errorMessage)
        assertTrue(vm.state.value.previewState.nextRunsMs.isEmpty())
    }
}
