package com.agentflow.mobile.e2e

import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.EvidenceDetail
import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OptionalFieldPatch
import com.agentflow.mobile.core.model.SwarmBatchState
import com.agentflow.mobile.core.model.SwarmPlanException
import com.agentflow.mobile.core.model.SwarmSlicePatch
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.AfActRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.AfActionRepositoryImpl
import com.agentflow.mobile.data.repository.SwarmBatchRepositoryImpl
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.repository.EvidenceImageRepository
import com.agentflow.mobile.domain.repository.EvidenceRepository
import com.agentflow.mobile.ui.screens.SwarmPlanSection
import com.agentflow.mobile.ui.screens.workActions
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import com.agentflow.mobile.viewmodel.SwarmPlanActions
import com.agentflow.mobile.viewmodel.SwarmPlanViewModel
import java.io.File
import java.security.MessageDigest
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

    private fun board(repo: String, actions: List<String>) = """
            {"schema":"af-board/1","state_root":"${File(root, "state").absolutePath}","global":{"hold":null,"roles":[]},"self":{"version":"0.1.0"},
             "projects":[{"id":"proj-2637","path":"$repo","kit":{"version":"2.0.0-alpha.2"},"board":{"schema":"af-board/1",
               "runs":[{"run":"$run","origin":"card:c1","desired":"live","card_state":"NEEDS_YOU","actions":[${actions.joinToString(",")}]}],
               "requests":[],"cards":[{"key":"c1","origin":"card:c1","title":"승인할 작업","provider":"never-seen-provider","host":"h1","request_id":"q1","run":"$run","card_state":"NEEDS_YOU"}],
               "prs":[],"roles":[],"scope":null,"control":{"hold":null},"project":{"id":"proj-2637"},"capacity":{"max_live_runs":2,"counted":1}}}]}
    """.trimIndent()

    private fun startBoard(everyAnswerConsumesItsAction: Boolean = false) {
        val repo = File(root, "work").canonicalPath
        val actions = listOf(
            """{"op":"approve","label":"Approve","approval_id":"tok-1","argv":$approveArgv}""",
            """{"op":"decide","label":"Choose","decision":"dec-1","question":"어느 쪽으로 할까요?","choices":[{"label":"안전한 길 / \"A\"","argv":$choiceArgv}]}""",
            """{"op":"decide","label":"Write","decision":"dec-2","question":"이름은?","input":"text","argv":$textArgv}""",
        )
        File(root, "board.json").writeText(board(repo, actions))
        if (everyAnswerConsumesItsAction) {
            actions.indices.forEach { File(root, "board-$it.json").writeText(board(repo, actions.drop(it + 1))) }
        }
        val af = File(root, "bin/af").apply {
            writeText(
                """
                #!/bin/sh
                case "${'$'}1" in
                  host) echo 11111111-1111-4111-8111-111111111111 ;;
                  state-root) echo '{"resolved":"${File(root, "state").absolutePath}"}' ;;
                  status) /bin/cat "${root.absolutePath}/board.json" ;;
                  continue|decision)
                    if [ -f "${root.absolutePath}/die" ]; then kill -9 ${'$'}${'$'}; fi
                    line="${'$'}{AF_HUMAN_SURFACE:-unset}"
                    for arg in "${'$'}@"; do line="${'$'}line|${'$'}arg"; done
                    case "${'$'}*" in *--text-stdin) line="${'$'}line|stdin=${'$'}(/bin/cat)" ;; esac
                    printf '%s\n' "${'$'}line" >> "${root.absolutePath}/acts.log"
                    for next in "${root.absolutePath}"/board-*.json; do
                      if [ -f "${'$'}next" ]; then /bin/mv "${'$'}next" "${root.absolutePath}/board.json"; fi
                      break
                    done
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
        startBoard(everyAnswerConsumesItsAction = true)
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
        assertTrue(late.awaitingSnapshot)
        assertEquals(emptyList<String>(), acts())

        val viewModel = EvidenceViewModel(
            object : EvidenceRepository {
                override suspend fun loadEvidence(target: EvidenceTarget) = Result.failure<EvidenceDetail>(IllegalStateException())
            },
            repository(token, phone),
            object : EvidenceImageRepository {
                override suspend fun load(visual: VisualEvidence) = Result.failure<EvidenceImage>(IllegalStateException())
            },
        )
        var shown by mutableStateOf(target)
        compose.setContent {
            val state by viewModel.state.collectAsState()
            AgentFlowTheme {
                LazyColumn {
                    workActions(shown.actions, state.attempts[run], null, { viewModel.reread(run) }) { action, answer ->
                        viewModel.act(shown, action, answer)
                    }
                }
            }
        }

        fun answer(action: AfActionRef, press: () -> Unit) {
            press()
            await {
                val button = viewModel.state.value.attempts[run]?.button
                assertTrue(button.toString(), button !is ActionButtonState.Refused)
                button is ActionButtonState.Accepted
            }
            await {
                val evidence = runBlocking { phone.snapshots.fetchSnapshot().getOrThrow() }.evidence
                shown = evidence.firstOrNull { it.runId == run } ?: shown.copy(actions = emptyList())
                viewModel.onSnapshot(evidence)
                val waiting = viewModel.state.value.attempts[run]?.isWaiting == true
                assertTrue("the sent action can be pressed again", waiting || shown.actions.none { it.actionKey == action.actionKey })
                !waiting
            }
        }

        answer(target.actions[0]) { compose.onNodeWithText("승인").performClick() }
        assertEquals(target.actions.drop(1).map { it.actionKey }, shown.actions.map { it.actionKey })
        assertEquals(listOf(0, 1), shown.actions.map { it.index })
        answer(target.actions[1]) { compose.onNodeWithText("안전한 길 / \"A\"").performClick() }
        answer(target.actions[2]) {
            compose.onNodeWithTag("work-action-text-0").performTextInput("새 이름")
            compose.onNodeWithText("답변 보내기").performClick()
        }
        assertEquals(expectedActs, acts())
    }

    @Test
    fun anAfRunThatEndsWithoutAnExitCodeIsNotReportedAsDone() {
        startBoard()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val phone = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val target = waitForTarget(phone)
        File(root, "die").createNewFile()

        val outcome = runBlocking { repository(token, phone).act(target, target.actions.first(), AfActionAnswer()).getOrThrow() }

        assertTrue(!outcome.accepted)
        assertTrue(outcome.awaitingSnapshot)
        assertEquals("결과를 확인하지 못했어요. 접수됐을 수 있으니 새 상태를 확인해 주세요.", outcome.detail)
    }

    @Test
    fun swarmPlanListReviseConflictAndRejectWorkOnRealServerAndRefuseReadonly() {
        val workDir = File(root, "work")
        File(workDir, "a.txt").writeText("alpha\n")
        File(workDir, "b.txt").writeText("beta\n")
        fun runGit(vararg args: String): String {
            val process = ProcessBuilder(listOf("git") + args)
                .directory(workDir)
                .redirectErrorStream(true)
                .start()
            val out = process.inputStream.bufferedReader().readText().trim()
            check(process.waitFor() == 0) { out }
            return out
        }
        runGit("init")
        runGit("add", "a.txt", "b.txt")
        runGit("-c", "user.name=test", "-c", "user.email=test@example.com", "commit", "-m", "init")
        val baseOid = runGit("rev-parse", "HEAD")

        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"swarm-proj-3281","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")

        val planId = "plan-3281"
        val bodyJson = """{"baseOid":"$baseOid","slices":[{"ref":"s1","task":"First task","ownedPaths":["a.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":"high","composition":{"selector":".af/workflows/ship.json","label":"Ship Flow","disposition":"strict","sha256":"0123456789abcdef112233"}},{"ref":"s2","task":"Second task","ownedPaths":["b.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":null,"composition":null}]}"""
        val planSha = MessageDigest.getInstance("SHA-256")
            .digest(bodyJson.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }
        val sqlBody = bodyJson.replace("'", "''")
        val now = "2026-12-26T00:00:00Z"
        sqlite(
            """
            INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, created_at, updated_at)
            VALUES ('note-3281', '$projectId', 'plan', '$sqlBody', '$planId', '$planSha', '$now', '$now');
            INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, created_at, updated_at)
            VALUES
              ('$planId:s1:1', '$projectId', 'plan', 'scoped', 'user', '["a.txt"]', '$planId', '$planSha', 0, 0, '$planId:attempt-0:s1', 'claude', 'sonnet', 'high', '$now', '$now'),
              ('$planId:s2:1', '$projectId', 'plan', 'scoped', 'user', '["b.txt"]', '$planId', '$planSha', 0, 0, '$planId:attempt-0:s2', 'claude', 'sonnet', NULL, '$now', '$now');
            """.trimIndent(),
        )

        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val ownerPhone = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val readonlyPhone = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val ownerRepo = swarmRepository(ownerToken, ownerPhone)
        val readonlyRepo = swarmRepository(readonlyToken, readonlyPhone)

        val listed = runBlocking { ownerRepo.listBatches(projectId, state = "all", limit = 20).getOrThrow() }
        val initial = listed.single { it.batchId == planId }
        assertEquals(SwarmBatchState.PROPOSED, initial.state)
        assertEquals("Ship Flow", initial.slices.first { it.ref == "s1" }.composition?.label)

        val roErr = runBlocking {
            readonlyRepo.approveBatch(projectId, planId, planSha, compositionsShown = true)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, roErr.httpStatus)
        assertEquals("forbidden", roErr.errorCode)

        val notShownErr = runBlocking {
            ownerRepo.approveBatch(projectId, planId, planSha, compositionsShown = false)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(409, notShownErr.httpStatus)
        assertEquals("composition_not_shown", notShownErr.errorCode)
        assertTrue(notShownErr.needsRefresh)

        val mismatchErr = runBlocking {
            ownerRepo.approveBatch(projectId, planId, "0000", compositionsShown = true)
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(409, mismatchErr.httpStatus)
        assertEquals("plan_sha_mismatch", mismatchErr.errorCode)
        assertTrue(mismatchErr.needsRefresh)

        val revised = runBlocking {
            ownerRepo.reviseBatch(
                projectId = projectId,
                batchId = planId,
                planSha = planSha,
                baseOid = null,
                slices = listOf(
                    SwarmSlicePatch(
                        ref = "s1",
                        task = "First task revised",
                        ownedPaths = listOf("a.txt"),
                        acceptanceCommand = "true",
                        provider = "claude",
                        model = "sonnet",
                        effortChange = OptionalFieldPatch.Unchanged,
                        compositionChange = OptionalFieldPatch.Unchanged,
                    ),
                    SwarmSlicePatch(
                        ref = "s2",
                        task = "Second task",
                        ownedPaths = listOf("b.txt"),
                        acceptanceCommand = "true",
                        provider = "claude",
                        model = "sonnet",
                        effortChange = OptionalFieldPatch.Unchanged,
                        compositionChange = OptionalFieldPatch.Unchanged,
                    ),
                ),
            ).getOrThrow()
        }
        assertTrue(revised.planSha != planSha)
        val s1AfterRevise = revised.slices.single { it.ref == "s1" }
        assertEquals("high", s1AfterRevise.effort)
        assertEquals("Ship Flow", s1AfterRevise.composition?.label)
        assertEquals("0123456789ab", s1AfterRevise.composition?.sha256Short)

        val vm = SwarmPlanViewModel(ownerRepo).apply { bind(ownerPhone.host, projectId) }
        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme(darkTheme = false) {
                ProvideNaraSheetHost {
                    SwarmPlanSection(
                        state = state,
                        canEdit = true,
                        authExpired = false,
                        isOffline = false,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        actions = SwarmPlanActions(
                            onRefresh = vm::refresh,
                            onApprove = vm::approve,
                            onReject = vm::reject,
                            onRevise = vm::revise,
                            onRetry = vm::retry,
                        ),
                    )
                }
            }
        }
        await { vm.state.value.batches.any { it.batchId == planId && it.planSha == revised.planSha } }
        compose.onNodeWithText("작업 흐름: Ship Flow").assertExists()

        runBlocking { ownerRepo.rejectBatch(projectId, planId, revised.planSha).getOrThrow() }
        vm.refresh()
        await { vm.state.value.batches.firstOrNull { it.batchId == planId }?.state == SwarmBatchState.REJECTED }

        val retryRejectedErr = runBlocking {
            ownerRepo.retryBatch(projectId, planId, revised.planSha, listOf("s1"))
        }.exceptionOrNull() as SwarmPlanException
        assertTrue(retryRejectedErr.httpStatus in setOf(400, 409))
        val readonlyRetryErr = runBlocking {
            readonlyRepo.retryBatch(projectId, planId, revised.planSha, listOf("s1"))
        }.exceptionOrNull() as SwarmPlanException
        assertEquals(403, readonlyRetryErr.httpStatus)
        assertEquals("forbidden", readonlyRetryErr.errorCode)

        val approvePlanId = "plan-3281-approve"
        val approveBody = """{"baseOid":"$baseOid","slices":[{"ref":"s1","task":"Approve slice","ownedPaths":["a.txt"],"acceptanceCommand":"true","provider":"claude","model":"sonnet","effort":null,"composition":null}]}"""
        val approveSha = MessageDigest.getInstance("SHA-256")
            .digest(approveBody.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }
        val approveSqlBody = approveBody.replace("'", "''")
        sqlite(
            """
            INSERT INTO pm_swarm_notes (note_id, project_id, kind, body_json, plan_id, plan_sha, created_at, updated_at)
            VALUES ('note-3281-approve', '$projectId', 'plan', '$approveSqlBody', '$approvePlanId', '$approveSha', '$now', '$now');
            INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, declared_owned_paths_json, plan_id, plan_sha, authorized_estop_epoch, start_attempted, request_id, pinned_provider, pinned_model, pinned_effort, created_at, updated_at)
            VALUES ('$approvePlanId:s1:1', '$projectId', 'plan', 'scoped', 'user', '["a.txt"]', '$approvePlanId', '$approveSha', 0, 0, '$approvePlanId:attempt-0:s1', 'claude', 'sonnet', NULL, '$now', '$now');
            """.trimIndent(),
        )
        val approveResult = runBlocking {
            ownerRepo.approveBatch(projectId, approvePlanId, approveSha, compositionsShown = true)
        }
        assertTrue(
            "expected approveBatch success or structured SwarmPlanException, got ${approveResult.exceptionOrNull()}",
            approveResult.isSuccess || approveResult.exceptionOrNull() is SwarmPlanException,
        )
        val retryAfterApprove = runBlocking {
            ownerRepo.retryBatch(projectId, approvePlanId, approveSha, listOf("s1"))
        }
        assertTrue(
            "expected retryBatch success or structured SwarmPlanException, got ${retryAfterApprove.exceptionOrNull()}",
            retryAfterApprove.isSuccess || retryAfterApprove.exceptionOrNull() is SwarmPlanException,
        )
    }

    private fun repository(token: String, phone: Device): AfActionRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return AfActionRepositoryImpl(
            InMemoryHostRepository(listOf(phone.host), token),
            NetworkModule.provideApiService(NetworkModule.provideRetrofit(http, json)),
        )
    }

    private fun swarmRepository(token: String, phone: Device): SwarmBatchRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(phone.host.baseUrl, token, phone.host.id, phone.host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return SwarmBatchRepositoryImpl(
            InMemoryHostRepository(listOf(phone.host), token),
            NetworkModule.provideSwarmBatchApi(NetworkModule.provideRetrofit(http, json)),
        )
    }
}
