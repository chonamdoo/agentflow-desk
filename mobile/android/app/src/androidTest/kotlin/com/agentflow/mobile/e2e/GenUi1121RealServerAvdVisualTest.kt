package com.agentflow.mobile.e2e

import android.util.Log
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotDetailSummary
import com.agentflow.mobile.core.model.BotRoutineSummary
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiStatus
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.BotApprovalsResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.repository.GenUiRepositoryImpl
import com.agentflow.mobile.domain.mvi.BotChatComposerState
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.FormSubmitState
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.repository.BotBrowserRepository
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.BotStreamRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.domain.usecase.ObserveBotLiveRunUseCase
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.viewmodel.BotLiveViewModel
import java.net.HttpURLConnection
import java.net.URL
import kotlin.math.abs
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class GenUi1121RealServerAvdVisualTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    @Test
    fun realGenUiRepositoryImplAndProductApiAgainstLiveServer() {
        val args = InstrumentationRegistry.getArguments()
        val baseUrl = args.getString("af1121_base_url")?.trim().orEmpty().trimEnd('/')
        val token = args.getString("af1121_token")?.trim().orEmpty()
        val botId = args.getString("af1121_bot_id")?.trim().orEmpty()
        val botName = args.getString("af1121_bot_name")?.trim().orEmpty().ifEmpty { "Ops Bot" }
        val blockId = args.getString("af1121_block_id")?.trim().orEmpty()
        val isDark = args.getString("af1121_dark")?.trim()?.equals("true", ignoreCase = true) ?: true
        val prefix = args.getString("af1121_prefix")?.trim().orEmpty().ifEmpty { if (isDark) "dark" else "light" }
        require(baseUrl.startsWith("http://") && token.isNotEmpty() && botId.isNotEmpty() && blockId.isNotEmpty())

        val registry = ActiveHostRegistry()
        registry.update(baseUrl = baseUrl, bearerToken = token, hostId = "live-1121", pairedAtEpochMs = 1L)
        val interceptor = DynamicHostInterceptor(registry)
        val okHttp = NetworkModule.provideOkHttpClient(interceptor)
        val prodJson = NetworkModule.provideJson()
        val provideRetrofit = NetworkModule::class.java.methods.single { it.name == "provideRetrofit" }
        val provideApiService = NetworkModule::class.java.methods.single { it.name == "provideApiService" }
        val retrofit = provideRetrofit.invoke(NetworkModule, okHttp, prodJson)
        val realApi = provideApiService.invoke(NetworkModule, retrofit) as AgentFlowApiService

        fun makeProfile(scopeWire: String) = HostProfile(
            id = "live-1121",
            displayName = "live-host",
            baseUrl = baseUrl,
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scopeWire,
            isActive = true,
            pairedAtEpochMs = 1L,
        )

        val activeProfileFlow = MutableStateFlow<HostProfile?>(makeProfile(MobileScope.MOBILE_STANDARD.wire))
        val profilesFlow = MutableStateFlow(listOf(activeProfileFlow.value!!))
        val hostRepo = object : HostConnectionRepository {
            override val profiles: StateFlow<List<HostProfile>> = profilesFlow
            override val activeProfile: StateFlow<HostProfile?> = activeProfileFlow
            override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
            override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
                activeProfileFlow.value = profile
                profilesFlow.value = listOf(profile)
                registry.update(baseUrl = profile.baseUrl, bearerToken = bearerToken ?: token, hostId = profile.id, pairedAtEpochMs = profile.pairedAtEpochMs)
            }
            override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfileFlow.value
            override suspend fun removeProfile(profileId: String) = Unit
            override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(activeProfileFlow.value!!)
            override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
            override suspend fun activeBearerToken(): String = token
            override suspend fun previewHost(baseUrl: String) = HostPreview()
            override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        }

        val realGenUiRepo: GenUiRepository = GenUiRepositoryImpl(hostRepo, realApi)
        assertEquals(GenUiRepositoryImpl::class.java, realGenUiRepo.javaClass)

        suspend fun httpGet(path: String, withAuth: Boolean = true): Pair<Int, String> =
            withContext(Dispatchers.IO) {
                val conn = URL("$baseUrl$path").openConnection() as HttpURLConnection
                conn.requestMethod = "GET"
                conn.connectTimeout = 10_000
                conn.readTimeout = 10_000
                if (withAuth) {
                    conn.setRequestProperty("Authorization", "Bearer $token")
                }
                val code = conn.responseCode
                val stream = if (code in 200..299) conn.inputStream else (conn.errorStream ?: conn.inputStream)
                val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
                conn.disconnect()
                code to text
            }

        suspend fun wireSubmitPostCount(): Int {
            val (code, text) = httpGet("/__wire_counts", withAuth = false)
            assertEquals("wire counts probe failed: $text", 200, code)
            return json.parseToJsonElement(text).jsonObject["submit_posts"]!!.jsonPrimitive.int
        }

        suspend fun wireSubmitStatuses(): List<Int> {
            val (code, text) = httpGet("/__wire_counts", withAuth = false)
            assertEquals("wire counts probe failed: $text", 200, code)
            return json.parseToJsonElement(text).jsonObject["submit_statuses"]!!.jsonArray.map { it.jsonPrimitive.int }
        }

        suspend fun loadServerBlock(expectedStatus: String): GenUiGateResult.Allowed {
            val (code, text) = httpGet("/api/bots/$botId/genui")
            assertEquals("GET /api/bots/$botId/genui failed: $text", 200, code)
            val blocksJson = json.parseToJsonElement(text).jsonObject["blocks"]?.jsonArray.orEmpty()
            val rawObj = blocksJson
                .map { it.jsonObject }
                .first { it["blockId"]?.jsonPrimitive?.contentOrNull == blockId }
            val rawStatus = rawObj["status"]?.jsonPrimitive?.contentOrNull?.lowercase().orEmpty()
            assertEquals("Server block status mismatch for $blockId", expectedStatus, rawStatus)
            val activity = AgUiActivity(
                messageId = "genui:$blockId",
                activityType = GenUiActivityMapper.ACTIVITY_TYPE,
                content = rawObj,
                updatedAt = System.currentTimeMillis(),
            )
            val evaluated = GenUiActivityMapper.evaluate(botName, listOf(activity))
            return evaluated.filterIsInstance<GenUiGateResult.Allowed>().single()
        }

        suspend fun loadApprovalsC17(): ImmutableList<BotApprovalItem> {
            val (code, text) = httpGet("/api/bots/approvals")
            assertEquals(200, code)
            val dto = json.decodeFromString(BotApprovalsResponseDto.serializer(), text)
            val cardsById = dto.cards.associateBy { it.approvalId }
            return dto.approvals.map { item -> DeskMappers.mapApproval(item, cardsById[item.approvalId]) }.toImmutableList()
        }

        val bot = BotSummary(
            botId = botId,
            slug = "ops",
            displayName = botName,
            role = "C13A 배포 양식 점검",
            cardState = CardState.IDLE,
            characterState = BotCharacterState.IDLE,
            hueSlot = AgentHueSlot.SLOT_1,
            policyEpoch = 1,
            activeRunId = null,
            stateRaw = "active",
        )

        fun makeViewModel(): BotLiveViewModel {
            val streamRepo = object : BotStreamRepository {
                override fun observeBotStream(botId: String, runId: String?): Flow<AgUiStreamSignal> =
                    flowOf(AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE))
            }
            val chatRepo = object : BotChatRepository {
                override suspend fun loadMessages(botId: String, conversationId: String?) = Result.success(BotChatThread())
                override suspend fun sendMessage(botId: String, prompt: String, conversationId: String?, selection: ChatModelOption?) =
                    Result.success(BotChatSendResult())
                override suspend fun stopConversation(botId: String, conversationId: String): Result<Unit> =
                    error("Unexpected stopConversation")
                override suspend fun toggleBotMcpInstall(
                    installId: String,
                    botId: String,
                    enabled: Boolean,
                ): Result<com.agentflow.mobile.core.model.McpInstallSummary> =
                    error("Unexpected toggleBotMcpInstall")
            }
            val opsRepo = object : BotOperationsRepository {
                override suspend fun loadBotDetail(botId: String) = Result.success(BotDetailSummary(bot = bot))
                override suspend fun toggleBotPaused(botId: String, paused: Boolean) = Result.success(bot)
                override suspend fun toggleRoutinePaused(botId: String, routineId: String, paused: Boolean) =
                    Result.failure<BotRoutineSummary>(UnsupportedOperationException())
                override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, approved: Boolean, reason: String?) =
                    Result.failure<WorkflowRunSummary>(UnsupportedOperationException())
                override suspend fun loadTemplates() =
                    Result.success(emptyList<BotTemplateCategory>() to emptyList<BotTemplateSummary>())
                override suspend fun loadConnectors() = Result.success(emptyList<ConnectorHealthSummary>())
                override suspend fun deleteBot(botId: String): Result<Unit> = error("Unexpected deleteBot")
                override suspend fun loadScheduleCalendar(tzOffsetMinutes: Int): Result<com.agentflow.mobile.core.model.ScheduleCalendarSnapshot> =
                    error("Unexpected loadScheduleCalendar")
                override suspend fun parseNaturalLanguageSchedule(
                    text: String,
                    tzOffsetMinutes: Int,
                ): Result<com.agentflow.mobile.core.model.ParsedScheduleDraft> =
                    error("Unexpected parseNaturalLanguageSchedule")
                override suspend fun createRoutine(
                    botId: String,
                    spec: com.agentflow.mobile.core.model.RoutineWriteSpec,
                ): Result<BotRoutineSummary> = error("Unexpected createRoutine")
                override suspend fun updateRoutine(
                    botId: String,
                    routineId: String,
                    spec: com.agentflow.mobile.core.model.RoutineWriteSpec,
                ): Result<BotRoutineSummary> = error("Unexpected updateRoutine")
                override suspend fun deleteRoutine(botId: String, routineId: String): Result<Unit> =
                    error("Unexpected deleteRoutine")
                override suspend fun runRoutineNow(botId: String, routineId: String): Result<String> =
                    error("Unexpected runRoutineNow")
                override suspend fun setBotExecutionMode(botId: String, executionMode: String): Result<BotSummary> =
                    error("Unexpected setBotExecutionMode")
            }
            return BotLiveViewModel(
                observeBotLiveRun = ObserveBotLiveRunUseCase(streamRepo),
                genUi = realGenUiRepo,
                botChat = chatRepo,
                botBrowser = object : BotBrowserRepository {
                    override suspend fun loadScreenshot(botId: String, artifactId: String) =
                        Result.failure<ByteArray>(UnsupportedOperationException())
                    override suspend fun resolveWall(botId: String, action: String, runId: String?) =
                        Result.failure<Unit>(UnsupportedOperationException())
                },
                botOperations = opsRepo,
                deskRealtime = object : com.agentflow.mobile.domain.repository.DeskRealtimeRepository {
                    override fun observeEvents(): Flow<com.agentflow.mobile.core.model.DeskRealtimeEvent> =
                        kotlinx.coroutines.flow.emptyFlow()
                },
            )
        }

        val initialOpenBlock = runBlocking { loadServerBlock(GenUiStatus.OPEN) }

        activeProfileFlow.value = makeProfile(MobileScope.MOBILE_READONLY.wire)
        val postsBeforeReadOnly = runBlocking { wireSubmitPostCount() }
        val readOnlyVm = makeViewModel()
        readOnlyVm.submitForm(botId, initialOpenBlock, mapOf("target" to "staging"))
        waitUntil(5_000L) { readOnlyVm.formStates.value[initialOpenBlock.id] is FormSubmitState.Failed }
        val roFailed = readOnlyVm.formStates.value[initialOpenBlock.id] as FormSubmitState.Failed
        assertTrue("Expected mobile_readonly failure message, got: ${roFailed.message}", roFailed.message.contains("mobile_readonly"))
        val readOnlyPosts = runBlocking { wireSubmitPostCount() } - postsBeforeReadOnly
        assertEquals("Read-only submit via real GenUiRepositoryImpl must send 0 wire POSTs", 0, readOnlyPosts)

        activeProfileFlow.value = makeProfile(MobileScope.MOBILE_STANDARD.wire)
        val primaryVm = makeViewModel()
        var activeVm by mutableStateOf(primaryVm)
        var blocks by mutableStateOf<ImmutableList<GenUiGateResult>>(persistentListOf(initialOpenBlock))
        var approvals by mutableStateOf<ImmutableList<BotApprovalItem>>(persistentListOf())

        composeRule.setContent {
            val formStates by activeVm.formStates.collectAsStateWithLifecycle()
            AgentFlowTheme(darkTheme = isDark) {
                BotThreadScreen(
                    bot = bot,
                    live = BotLiveUiState(
                        bot = bot,
                        streamState = AgUiStreamState(connectionStatus = AgUiConnectionStatus.LIVE),
                        genUiBlocks = blocks,
                    ),
                    composerStateFlow = MutableStateFlow(BotChatComposerState()),
                    approvals = approvals,
                    inbox = InboxUiState(),
                    nowMs = System.currentTimeMillis(),
                    dispatchInbox = {},
                    formStates = formStates,
                    onSubmitForm = { block, values ->
                        activeVm.submitForm(botId, block, values)
                    },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    canToggleMcp = false,
                    onOpenApproval = {},
                    onBack = {},
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    modifier = Modifier.fillMaxSize(),
                )
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("보내면 승인 카드로 올라갑니다").assertIsDisplayed()
        composeRule.onNodeWithText("보내기").assertIsDisplayed()
        capture("$prefix-01-before-submit")

        val postsBefore201 = runBlocking { wireSubmitPostCount() }
        composeRule.onNodeWithText("보내기").performClick()
        waitUntil(10_000L) { primaryVm.formStates.value[initialOpenBlock.id] is FormSubmitState.Accepted }
        val postsFor201 = runBlocking { wireSubmitPostCount() } - postsBefore201
        assertEquals("Initial submit via real GenUiRepositoryImpl+AgentFlowApiService must send 1 wire POST", 1, postsFor201)
        assertEquals(listOf(201), runBlocking { wireSubmitStatuses() })

        approvals = runBlocking { loadApprovalsC17() }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("최초 제출 접수됨 · 승인 대기").assertIsDisplayed()
        composeRule.onNodeWithText("승인 카드 열기").assertIsDisplayed()
        composeRule.onAllNodesWithText("보내기").assertCountEquals(0)
        assertEquals(1, approvals.count { it.actionId == "genui:$blockId" })

        val postsBeforeRetap = runBlocking { wireSubmitPostCount() }
        primaryVm.submitForm(botId, initialOpenBlock, mapOf("target" to "staging"))
        Thread.sleep(300L)
        val retapPosts = runBlocking { wireSubmitPostCount() } - postsBeforeRetap
        assertEquals("Re-tap after Accepted must send 0 wire POSTs", 0, retapPosts)

        val rootBounds = composeRule.onRoot().fetchSemanticsNode().boundsInRoot
        val ctaBounds = composeRule.onAllNodesWithText("승인 카드 열기").onFirst().fetchSemanticsNode().boundsInRoot
        val padLeft = ctaBounds.left - rootBounds.left
        val padRight = rootBounds.right - ctaBounds.right
        val symDiff = abs(padLeft - padRight)
        Log.i(TAG, "stage=after_201 rootW=${rootBounds.width} cta=[${ctaBounds.left},${ctaBounds.top},${ctaBounds.right},${ctaBounds.bottom}] padL=$padLeft padR=$padRight symDiff=$symDiff")
        assertTrue("Symmetric horizontal padding diff too large: $symDiff", symDiff <= 1.5f)
        assertTrue("CTA clipped outside root width", ctaBounds.left >= 0f && ctaBounds.right <= rootBounds.right)
        capture("$prefix-02-after-submit-201")

        val dupVm = makeViewModel()
        activeVm = dupVm
        composeRule.waitForIdle()
        val postsBefore409 = runBlocking { wireSubmitPostCount() }
        dupVm.submitForm(botId, initialOpenBlock, mapOf("target" to "staging"))
        waitUntil(10_000L) { dupVm.formStates.value[initialOpenBlock.id] is FormSubmitState.AlreadySubmitted }
        val postsFor409 = runBlocking { wireSubmitPostCount() } - postsBefore409
        assertEquals("Duplicate 409 probe via real GenUiRepositoryImpl+AgentFlowApiService must send 1 wire POST", 1, postsFor409)
        assertEquals(listOf(201, 409), runBlocking { wireSubmitStatuses() })
        approvals = runBlocking { loadApprovalsC17() }
        composeRule.waitForIdle()
        assertEquals("Duplicate 409 must keep approval count at 1", 1, approvals.count { it.actionId == "genui:$blockId" })
        composeRule.onNodeWithText("이미 제출됨 · 중복 차단").assertIsDisplayed()
        composeRule.onNodeWithText("승인 카드 열기").assertIsDisplayed()
        capture("$prefix-03-after-409-duplicate")

        val refetchedSubmittedBlock = runBlocking { loadServerBlock(GenUiStatus.SUBMITTED) }
        assertTrue("Real server re-fetched block must have isSubmitted=true", refetchedSubmittedBlock.isSubmitted)
        val reentryVm = makeViewModel()
        activeVm = reentryVm
        blocks = persistentListOf(refetchedSubmittedBlock)
        approvals = runBlocking { loadApprovalsC17() }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("제출 기록됨 · 재전송 불가").assertIsDisplayed()
        composeRule.onNodeWithText("승인 카드 열기").assertIsDisplayed()
        composeRule.onAllNodesWithText("보내기").assertCountEquals(0)

        val postsBeforeReentrySubmit = runBlocking { wireSubmitPostCount() }
        reentryVm.submitForm(botId, refetchedSubmittedBlock, mapOf("target" to "staging"))
        Thread.sleep(300L)
        val reentryResendPosts = runBlocking { wireSubmitPostCount() } - postsBeforeReentrySubmit
        assertEquals("Re-entry after real server re-fetch must send 0 wire POSTs", 0, reentryResendPosts)
        assertEquals("Approval count must remain 1 after real re-fetch re-entry", 1, approvals.count { it.actionId == "genui:$blockId" })
        assertEquals(listOf(201, 409), runBlocking { wireSubmitStatuses() })
        capture("$prefix-04-after-real-refetch-reentry")

        val finalStatuses = runBlocking { wireSubmitStatuses() }
        Log.i(
            TAG,
            "SUMMARY theme=$prefix repoClass=${realGenUiRepo.javaClass.name} submitStatuses=$finalStatuses readOnlyPosts=$readOnlyPosts postsFor201=$postsFor201 retapPosts=$retapPosts postsFor409=$postsFor409 reentryResendPosts=$reentryResendPosts matchingApprovals=${approvals.count { it.actionId == "genui:$blockId" }} symDiff=$symDiff",
        )
    }

    private fun waitUntil(timeoutMs: Long, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (condition()) return
            Thread.sleep(100L)
        }
        throw AssertionError("Condition did not become true within ${timeoutMs}ms")
    }

    private fun capture(stem: String) {
        val pfd = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(
            "screencap -p /data/local/tmp/af1121vis/$stem.png",
        )
        android.os.ParcelFileDescriptor.AutoCloseInputStream(pfd).bufferedReader().use { it.readText() }
        Log.i(TAG, "capture=$stem.png")
    }

    private companion object {
        const val TAG = "AF1121VIS"
    }
}
