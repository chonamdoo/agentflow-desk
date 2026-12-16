package com.agentflow.mobile.e2e

import android.content.Intent
import android.util.Log
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import com.agentflow.mobile.MainActivity

internal fun ComposeTestRule.withRealServerMainActivity(baseIntent: Intent, block: (MainActivity) -> Unit) {
    val launcher = RealServerMainActivityLauncher(this)
    var launched: MainActivity? = null
    try {
        launched = launcher.launchMainActivity(baseIntent)
        block(launched)
    } finally {
        launcher.finishAllMainActivities(launched)
    }
}

internal class RealServerMainActivityLauncher(private val composeRule: ComposeTestRule) {
    private fun runOnMain(block: () -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }

    fun launchMainActivity(baseIntent: Intent): MainActivity {
        finishAllMainActivities()
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val launchIntent = Intent(baseIntent).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
        }
        val launched = instrumentation.startActivitySync(launchIntent) as MainActivity
        waitForMainActivity(timeoutMs = 20_000L) { current ->
            current === launched && !current.isFinishing && !current.isDestroyed
        }
        instrumentation.waitForIdleSync()
        composeRule.waitForIdle()
        return launched
    }

    private fun waitForMainActivity(
        timeoutMs: Long,
        predicate: (MainActivity) -> Boolean,
    ): MainActivity {
        val deadlineMs = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadlineMs) {
            var matched: MainActivity? = null
            runOnMain {
                val current = ActivityLifecycleMonitorRegistry.getInstance()
                    .getActivitiesInStage(Stage.RESUMED)
                    .filterIsInstance<MainActivity>()
                    .lastOrNull()
                if (current != null && predicate(current)) {
                    matched = current
                }
            }
            matched?.let { return it }
            Thread.sleep(150L)
        }
        var lastInfo = "none"
        runOnMain {
            val last = ActivityLifecycleMonitorRegistry.getInstance()
                .getActivitiesInStage(Stage.RESUMED)
                .filterIsInstance<MainActivity>()
                .lastOrNull()
            lastInfo = "id=${last?.let(System::identityHashCode)}"
        }
        throw AssertionError("Timed out waiting for RESUMED MainActivity matching condition ($lastInfo)")
    }

    fun finishAllMainActivities(expectedActivity: MainActivity? = null) {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val monitor = ActivityLifecycleMonitorRegistry.getInstance()
        val liveStages = listOf(
            Stage.PRE_ON_CREATE,
            Stage.CREATED,
            Stage.STARTED,
            Stage.RESUMED,
            Stage.PAUSED,
            Stage.STOPPED,
            Stage.RESTARTED,
        )
        val tracked = LinkedHashSet<MainActivity>()
        if (expectedActivity != null) {
            tracked.add(expectedActivity)
        }
        runOnMain {
            for (stage in liveStages) {
                monitor.getActivitiesInStage(stage)
                    .filterIsInstance<MainActivity>()
                    .forEach { activity ->
                        tracked.add(activity)
                    }
            }
            tracked.forEach { activity ->
                if (!activity.isFinishing && !activity.isDestroyed) {
                    activity.finish()
                }
            }
        }
        val deadlineMs = System.currentTimeMillis() + 15_000L
        var allDestroyed = false
        var lastStages = ""
        while (System.currentTimeMillis() < deadlineMs) {
            runOnMain {
                for (stage in liveStages) {
                    monitor.getActivitiesInStage(stage)
                        .filterIsInstance<MainActivity>()
                        .forEach { activity ->
                            tracked.add(activity)
                            if (!activity.isFinishing && !activity.isDestroyed) {
                                activity.finish()
                            }
                        }
                }
                val anyLive = liveStages.any { stage ->
                    monitor.getActivitiesInStage(stage).any { it is MainActivity }
                }
                val stages = tracked.map { activity ->
                    val stage = monitor.getLifecycleStageOf(activity)
                    "${System.identityHashCode(activity)}:$stage(destroyed=${activity.isDestroyed})"
                }
                lastStages = stages.joinToString(", ")
                allDestroyed = !anyLive && tracked.all { activity ->
                    monitor.getLifecycleStageOf(activity) == Stage.DESTROYED
                }
            }
            if (allDestroyed) {
                break
            }
            Thread.sleep(150L)
        }
        instrumentation.waitForIdleSync()
        if (!allDestroyed) {
            throw AssertionError("MainActivity did not reach Stage.DESTROYED within 15s (tracked=[$lastStages])")
        }
        if (tracked.isNotEmpty()) {
            Log.i("RealServerMainActivity", "stage=after_destroy stages=[$lastStages]")
        }
    }
}
