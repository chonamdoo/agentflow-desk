package com.agentflow.mobile

import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.ParsedScheduleDraft
import com.agentflow.mobile.core.model.RoutineWriteSpec
import com.agentflow.mobile.core.model.ScheduleCalendarSnapshot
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
}
