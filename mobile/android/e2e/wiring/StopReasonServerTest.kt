package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class StopReasonServerTest : WiringServerCase() {
    private fun installStatefulAf(): File {
        val fixture = generateSequence(File(System.getProperty("user.dir") ?: ".").canonicalFile) { it.parentFile }
            .map { File(it, "server-rs/crates/af-desk-server/tests/fixtures/fake_af_stateful.sh") }
            .first { it.isFile }
        val af = File(root, "bin/af")
        fixture.copyTo(af)
        af.setExecutable(true)
        File(root, "bin/fake-af-state").mkdirs()
        File(root, "bin/fake-af-state/state_root").writeText(File(root, "state").absolutePath)
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${af.absolutePath}"}}""")
        return af
    }

    private fun startRunWithoutPermissionMode(af: File) {
        val started = ProcessBuilder(
            af.absolutePath,
            "start", "--origin", "card:stopped", "--host", "0190a1b2-c3d4-7e5f-8a9b-00000000f00d", "task",
        ).redirectErrorStream(true).start()
        val output = started.inputStream.bufferedReader().readText()
        check(started.waitFor() == 0) { output }
    }

    @Test
    fun theReasonARealServerGivesForAStoppedTaskIsOnTheTaskRowAndDetail() {
        val af = installStatefulAf()
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val readonly = Device(pairedToken(MobileScope.MOBILE_READONLY), MobileScope.MOBILE_READONLY.wire)
        fun load(device: Device): DeskSnapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }

        var snapshot by mutableStateOf(load(owner))
        assertTrue(snapshot.evidence.isEmpty())
        startRunWithoutPermissionMode(af)
        await {
            Thread.sleep(500)
            snapshot = load(owner)
            snapshot.evidence.any { it.stopReason != null }
        }
        val target = snapshot.evidence.single()
        val reason = requireNotNull(target.stopReason)
        assertEquals("자동 실행 권한 설정이 없어 직접 대화를 열어야 해요.", reason.summary)
        assertEquals(reason, load(readonly).evidence.single().stopReason)

        var openedRun by mutableStateOf<String?>(null)
        compose.setContent {
            AgentFlowTheme {
                val opened = openedRun
                if (opened == null) {
                    EvidenceListScreen(title = "변경", targets = snapshot.evidence, connected = true, onOpen = { openedRun = it.runId })
                } else {
                    EvidenceDetailScreen(
                        target = snapshot.evidence.firstOrNull { it.runId == opened },
                        unlocked = false,
                        state = EvidenceViewModel.State(),
                        onUnlock = {},
                        onSetMode = {},
                        onAct = { _, _ -> },
                        onLoadImage = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        compose.onNodeWithText("멈춘 까닭: ${reason.summary}").assertIsDisplayed()
        compose.onNodeWithText(target.title).performClick()
        await { openedRun == target.runId }
        compose.onNodeWithText("멈춘 까닭: ${reason.summary}").assertIsDisplayed()
        compose.onNodeWithText("다음에 할 일: ${reason.nextStep}").assertIsDisplayed()
    }
}
