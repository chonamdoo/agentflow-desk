package com.agentflow.mobile.e2e

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AfActionRepositoryImpl
import com.agentflow.mobile.domain.mvi.ActionButtonReducer
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.ui.screens.workActions
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class WorkApprovalServerTest : WiringServerCase() {
    private val run = "run-2637"
    private val approveArgv = """["continue","--run","$run","--approve","tok-1"]"""
    private val choiceArgv =
        """["decision","answer","--worktree","int-$run","--run","$run","--option","1","--if-unanswered","--","dec-1"]"""
    private val textArgv = """["decision","answer","--worktree","int-$run","--run","$run","--id","dec-2","--text-stdin"]"""

    private fun startBoard() {
        val repo = File(root, "work").canonicalPath
        val actions = """
            [{"op":"approve","label":"Approve","approval_id":"tok-1","argv":$approveArgv},
             {"op":"decide","label":"Choose","decision":"dec-1","question":"어느 쪽으로 할까요?","choices":[{"label":"안전한 길 / \"A\"","argv":$choiceArgv}]},
             {"op":"decide","label":"Write","decision":"dec-2","question":"이름은?","input":"text","argv":$textArgv}]
        """.trimIndent()
        File(root, "board.json").writeText(
            """
            {"schema":"af-board/1","state_root":"${File(root, "state").absolutePath}","global":{"hold":null,"roles":[]},"self":{"version":"0.1.0"},
             "projects":[{"id":"proj-2637","path":"$repo","kit":{"version":"2.0.0-alpha.2"},"board":{"schema":"af-board/1",
               "runs":[{"run":"$run","origin":"card:c1","desired":"live","card_state":"NEEDS_YOU","actions":$actions}],
               "requests":[],"cards":[{"key":"c1","origin":"card:c1","title":"승인할 작업","provider":"never-seen-provider","host":"h1","request_id":"q1","run":"$run","card_state":"NEEDS_YOU"}],
               "prs":[],"roles":[],"scope":null,"control":{"hold":null},"project":{"id":"proj-2637"},"capacity":{"max_live_runs":2,"counted":1}}}]}
            """.trimIndent(),
        )
        val af = File(root, "bin/af").apply {
            writeText(
                """
                #!/bin/sh
                case "${'$'}1" in
                  host) echo 11111111-1111-4111-8111-111111111111 ;;
                  state-root) echo '{"resolved":"${File(root, "state").absolutePath}"}' ;;
                  status) /bin/cat "${root.absolutePath}/board.json" ;;
                  continue|decision)
                    line="${'$'}{AF_HUMAN_SURFACE:-unset}"
                    for arg in "${'$'}@"; do line="${'$'}line|${'$'}arg"; done
                    case "${'$'}*" in *--text-stdin) line="${'$'}line|stdin=${'$'}(/bin/cat)" ;; esac
                    printf '%s\n' "${'$'}line" >> "${root.absolutePath}/acts.log"
                    echo '{"ok":true}' ;;
                  *) echo '{"ok":true}' ;;
                esac
                """.trimIndent() + "\n",
            )
            setExecutable(true)
        }
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${af.absolutePath}"}}""")
    }

    private fun waitForTarget(phone: Device): EvidenceTarget {
        var target: EvidenceTarget? = null
        await {
            target = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.evidence.firstOrNull { it.runId == run }
            target?.actions?.size == 3
        }
        return requireNotNull(target)
    }

    private fun acts() = File(root, "acts.log").takeIf { it.exists() }?.readLines().orEmpty()

    private val expectedActs = listOf(
        "1|continue|--run|$run|--approve|tok-1",
        "1|decision|answer|--worktree|int-$run|--run|$run|--option|1|--if-unanswered|--|dec-1",
        "1|decision|answer|--worktree|int-$run|--run|$run|--id|dec-2|--text-stdin|stdin=새 이름",
    )

    private fun answerFor(action: AfActionRef) = when {
        action.takesText -> AfActionAnswer(text = "새 이름")
        action.choices.isNotEmpty() -> AfActionAnswer(choice = action.choices.single())
        else -> AfActionAnswer()
    }

    @Test
    fun theKeysThePhoneBuildsAreTheOnesTheServerExpects() {
        startBoard()
        val phone = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val target = waitForTarget(phone)
        val inbox = call("GET", "/api/snapshot")["inbox"] as JsonArray
        val serverKeys = inbox.map { it.jsonObject }
            .mapNotNull { ((it["resolution"] as? JsonObject)?.get("af") as? JsonObject)?.get("body") as? JsonObject }
            .associate { it.text("index").toInt() to it.text("action_key") }
        assertEquals(serverKeys, target.actions.associate { it.index to it.actionKey })

        target.actions.forEach { action ->
            val answer = answerFor(action)
            call(
                "POST",
                "/api/af/act",
                json.encodeToString(
                    AfActRequestDto.serializer(),
                    AfActRequestDto(
                        project = target.projectId,
                        run = target.runId,
                        op = action.op,
                        index = action.index,
                        actionKey = requireNotNull(action.actionKey),
                        choice = answer.choice?.label,
                        choiceKey = answer.choice?.choiceKey,
                        text = answer.text,
                    ),
                ),
            )
        }
        assertEquals(expectedActs, acts())
    }

    @Test
    fun aPhoneApprovesDecidesAndAnswersFromTheScreenAndAReadonlyPhoneCannot() {
        startBoard()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val target = waitForTarget(phone)
        val refused = runBlocking {
            repository(pairedToken(MobileScope.MOBILE_READONLY), phone).act(target, target.actions.first(), AfActionAnswer()).getOrThrow()
        }
        assertTrue(!refused.accepted)
        assertEquals(emptyList<String>(), acts())

        val stale = target.actions.first().copy(actionKey = "stale")
        val late = runBlocking { repository(token, phone).act(target, stale, AfActionAnswer()).getOrThrow() }
        assertEquals("작업 상태가 바뀌어 실행하지 않았어요. 새 상태를 확인해 주세요.", late.detail)
        assertEquals(emptyList<String>(), acts())

        val state = MutableStateFlow<ActionButtonState>(ActionButtonState.Idle)
        compose.setContent {
            val shown by state.collectAsState()
            AgentFlowTheme {
                LazyColumn {
                    workActions(target.actions, shown, null) { action, answer ->
                        val outcome = runBlocking { repository(token, phone).act(target, action, answer).getOrThrow() }
                        state.value = ActionButtonReducer.outcome(outcome)
                    }
                }
            }
        }
        compose.onNodeWithText("승인").performClick()
        compose.waitForIdle()
        assertTrue(state.value.toString(), state.value is ActionButtonState.Accepted)
        state.value = ActionButtonReducer.onSnapshot(state.value)
        compose.onNodeWithText("안전한 길 / \"A\"").performClick()
        compose.waitForIdle()
        assertTrue(state.value.toString(), state.value is ActionButtonState.Accepted)
        state.value = ActionButtonReducer.onSnapshot(state.value)
        compose.onNodeWithTag("work-action-text-2").performTextInput("새 이름")
        compose.onNodeWithText("답변 보내기").performClick()
        compose.waitForIdle()
        assertTrue(state.value.toString(), state.value is ActionButtonState.Accepted)
        assertEquals(expectedActs, acts())
    }

    private fun repository(token: String, phone: Device): AfActionRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return AfActionRepositoryImpl(
            InMemoryHostRepository(listOf(phone.host), token),
            NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json)),
        )
    }
}
