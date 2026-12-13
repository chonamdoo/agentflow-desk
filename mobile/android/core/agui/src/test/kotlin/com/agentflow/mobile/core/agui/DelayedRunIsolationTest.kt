package com.agentflow.mobile.core.agui

import org.junit.Assert.assertEquals
import org.junit.Test

class DelayedRunIsolationTest {
    private val runningB = listOf(
        """{"type":"RUN_STARTED","threadId":"t","runId":"a","timestamp":10}""",
        """{"type":"STEP_STARTED","threadId":"t","runId":"a","stepName":"think","timestamp":11}""",
        """{"type":"RUN_FINISHED","threadId":"t","runId":"a","outcome":"success","timestamp":13}""",
        """{"type":"RUN_STARTED","threadId":"t","runId":"b","timestamp":14}""",
        """{"type":"STEP_STARTED","threadId":"t","runId":"b","stepName":"think","timestamp":15}"""
    ).fold(AgUiStreamState()) { s, raw -> AgUiStateReducer.reduce(s, AgUiEventParser.parse(raw)) }
    private fun verify(raw: String) {
        val after = AgUiStateReducer.reduce(runningB, AgUiEventParser.parse(raw))
        assertEquals(runningB, after)
    }
    @Test fun lateSameName() = verify("""{"type":"STEP_FINISHED","threadId":"t","runId":"a","stepName":"think","timestamp":12}""")
    @Test fun lateOtherName() = verify("""{"type":"STEP_FINISHED","threadId":"t","runId":"a","stepName":"other","timestamp":12}""")
    @Test fun duplicateFinish() = verify("""{"type":"RUN_FINISHED","threadId":"t","runId":"a","outcome":"success","timestamp":13}""")
    @Test fun lateError() = verify("""{"type":"RUN_ERROR","threadId":"t","runId":"a","message":"late","timestamp":13}""")
    @Test fun latePaddedRunId() = verify("""{"type":"RUN_ERROR","threadId":"t","runId":" a ","message":"late","timestamp":13}""")
    @Test fun runErrorClearsActiveStepsOnNonInterruptedRun() {
        val failed = AgUiStateReducer.reduce(
            runningB,
            AgUiEventParser.parse("""{"type":"RUN_ERROR","threadId":"t","runId":"b","code":"cancelled","message":"stopped","timestamp":16}"""),
        )
        assertEquals(emptyList<String>(), failed.activeSteps)
        val afterLateError = AgUiStateReducer.reduce(
            failed,
            AgUiEventParser.parse("""{"type":"RUN_ERROR","threadId":"t","runId":" b ","code":"late","message":"override","timestamp":17}"""),
        )
        assertEquals(failed, afterLateError)
    }
}
