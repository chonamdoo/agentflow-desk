package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountFailoverProjection
import com.agentflow.mobile.core.model.AccountFailoverProvider
import com.agentflow.mobile.core.model.AccountFailoverSnapshot
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.FailoverNoticeCopy
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderFailoverPolicyData
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.realtime.DeskRealtimeEventParser
import com.agentflow.mobile.domain.repository.AccountFailoverRepository
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.notification.OngoingStatusNotifier
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.AccountFailoverSectionPanel
import com.agentflow.mobile.ui.screens.FailoverToastBanner
import com.agentflow.mobile.ui.screens.LimitNoticeDialog
import com.agentflow.mobile.ui.screens.LocalAccountFailoverComposeObserver
import com.agentflow.mobile.viewmodel.SettingsViewModel
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.ImmutableMap
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.collections.immutable.toImmutableMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class AccountFailoverSettingsTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private class FakeHostRepo : HostConnectionRepository {
        private val profile = HostProfile(
            id = "h1",
            displayName = "desk.local",
            baseUrl = "https://desk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles = MutableStateFlow(listOf(profile))
        override val activeProfile = MutableStateFlow<HostProfile?>(profile)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private class FakeFailoverRepo : AccountFailoverRepository {
        val patchCalls = mutableListOf<Triple<AccountFailoverProvider, Boolean?, List<String>?>>()
        var rejectNextMessage: String? = null
        private val policies = linkedMapOf(
            AccountFailoverProvider.CLAUDE to ProviderFailoverPolicyData(false, persistentListOf("acc-c1")),
            AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(false, persistentListOf("acc-x1", "acc-x2")),
            AccountFailoverProvider.AGY to ProviderFailoverPolicyData(false, persistentListOf()),
        )
        private val accounts = persistentListOf(
            ProviderAccountItem("acc-c1", AccountFailoverProvider.CLAUDE, "Claude 개인", "subscription_cli", true, 0),
            ProviderAccountItem("acc-x1", AccountFailoverProvider.CODEX, "Codex 주계정", "subscription_cli", true, 0, isLimited = true, resetsAt = "2026-12-06T18:00:00Z"),
            ProviderAccountItem("acc-x2", AccountFailoverProvider.CODEX, "Codex 백업", "subscription_cli", true, 1, remainingPercent = 72),
            ProviderAccountItem("acc-a1", AccountFailoverProvider.AGY, "Agy 기본", "subscription_cli", true, 0),
        )

        override suspend fun load(): Result<AccountFailoverSnapshot> = Result.success(
            AccountFailoverSnapshot(
                policies = policies.toImmutableMap(),
                accounts = accounts,
            ),
        )

        override suspend fun patchPolicy(
            provider: AccountFailoverProvider,
            autoSwitchOnLimit: Boolean?,
            backupAccountIds: List<String>?,
        ): Result<ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData>> {
            patchCalls += Triple(provider, autoSwitchOnLimit, backupAccountIds)
            rejectNextMessage?.let { msg ->
                rejectNextMessage = null
                return Result.failure(IllegalStateException(msg))
            }
            val prev = policies[provider] ?: ProviderFailoverPolicyData()
            policies[provider] = ProviderFailoverPolicyData(
                autoSwitchOnLimit = autoSwitchOnLimit ?: prev.autoSwitchOnLimit,
                backupAccountIds = backupAccountIds?.toImmutableList() ?: prev.backupAccountIds,
            )
            return Result.success(policies.toImmutableMap())
        }
    }

    private fun makeViewModel(
        repo: AccountFailoverRepository = FakeFailoverRepo(),
        realtimeFlow: Flow<DeskRealtimeEvent> = MutableSharedFlow(),
    ): Pair<SettingsViewModel, AccountFailoverRepository> {
        val ctx = RuntimeEnvironment.getApplication()
        val rt = object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = realtimeFlow
        }
        val vm = SettingsViewModel(
            devicePrefs = DevicePrefs(ctx),
            hostRepository = FakeHostRepo(),
            notifier = OngoingStatusNotifier(ctx),
            accountFailoverRepository = repo,
            deskRealtime = rt,
        )
        return vm to repo
    }

    @Test
    fun togglePersistenceAndBackupReorderRoundTripThroughServerApiWithoutClientValidation() = runTest {
        val (vm, repoAny) = makeViewModel()
        val repo = repoAny as FakeFailoverRepo

        vm.loadAccountFailover()
        advanceUntilIdle()

        val initial = vm.accountFailover.value
        assertFalse(initial.slices.first { it.provider == AccountFailoverProvider.CODEX }.autoSwitchOnLimit)
        assertEquals(
            listOf("acc-x1", "acc-x2"),
            initial.slices.first { it.provider == AccountFailoverProvider.CODEX }.backupAccounts.map { it.id },
        )

        vm.setAutoSwitchOnLimit(AccountFailoverProvider.CODEX, true)
        advanceUntilIdle()
        assertTrue(vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CODEX }.autoSwitchOnLimit)
        assertEquals(1, repo.patchCalls.size)

        vm.moveBackupAccount(AccountFailoverProvider.CODEX, "acc-x2", -1)
        advanceUntilIdle()
        assertEquals(
            listOf("acc-x2", "acc-x1"),
            vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CODEX }.backupAccounts.map { it.id },
        )
        assertEquals(2, repo.patchCalls.size)

        repo.rejectNextMessage = "Server rejected unknown backup account"
        vm.addBackupAccount(AccountFailoverProvider.AGY, "acc-a1")
        advanceUntilIdle()
        val agySlice = vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.AGY }
        assertTrue(agySlice.backupAccounts.isEmpty())
        assertEquals("Server rejected unknown backup account", agySlice.errorMessage)
    }

    @Test
    fun composeUiToggleAndBackupReorderPersistAndRenderInDarkAndLight() {
        val (vm, _) = makeViewModel()
        vm.loadAccountFailover()
        testDispatcher.scheduler.advanceUntilIdle()

        var state by mutableStateOf(vm.accountFailover.value)
        var darkTheme by mutableStateOf(true)
        var hostView: View? = null

        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkTheme) {
                Box(
                    Modifier
                        .width(360.dp)
                        .background(AgentFlowTokens.colors.bg)
                        .padding(16.dp)
                        .verticalScroll(rememberScrollState()),
                ) {
                    AccountFailoverSectionPanel(
                        stateProvider = { state },
                        onRetryLoad = {},
                        onToggleAutoSwitch = { p, v ->
                            vm.setAutoSwitchOnLimit(p, v)
                            testDispatcher.scheduler.advanceUntilIdle()
                            state = vm.accountFailover.value
                        },
                        onMoveBackup = { p, id, d ->
                            vm.moveBackupAccount(p, id, d)
                            testDispatcher.scheduler.advanceUntilIdle()
                            state = vm.accountFailover.value
                        },
                        onAddBackup = { p, id ->
                            vm.addBackupAccount(p, id)
                            testDispatcher.scheduler.advanceUntilIdle()
                            state = vm.accountFailover.value
                        },
                        onRemoveBackup = { p, id ->
                            vm.removeBackupAccount(p, id)
                            testDispatcher.scheduler.advanceUntilIdle()
                            state = vm.accountFailover.value
                        },
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithTag("failover-toggle-codex").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertTrue(state.slices.first { it.provider == AccountFailoverProvider.CODEX }.autoSwitchOnLimit)
        composeRule.onNodeWithText("자동 전환 켜짐 · 백업 2개").assertIsDisplayed()

        composeRule.onNodeWithTag("failover-up-codex-acc-x2").performScrollTo().performClick()
        composeRule.waitForIdle()
        assertEquals(
            listOf("acc-x2", "acc-x1"),
            state.slices.first { it.provider == AccountFailoverProvider.CODEX }.backupAccounts.map { it.id },
        )
        composeRule.onNodeWithText("잔여 72%").assertIsDisplayed()
        composeRule.onNodeWithText("한도 도달").assertIsDisplayed()

        val shotDir = File("/tmp/af-p0-s26-7-mobile-screenshots")
        shotDir.mkdirs()
        for (isDark in listOf(true, false)) {
            darkTheme = isDark
            composeRule.waitForIdle()
            val cardBounds = composeRule.onNodeWithTag("failover-card-codex").getUnclippedBoundsInRoot()
            assertTrue(cardBounds.right.value <= 360.5f)
            val view = hostView
            if (view != null && view.width > 0 && view.height > 0) {
                val bmp = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
                view.draw(Canvas(bmp))
                val name = if (isDark) "android-failover-dark.png" else "android-failover-light.png"
                FileOutputStream(File(shotDir, name)).use { out ->
                    bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
        }
    }

    @Test
    fun recompositionCountUpdatesOnlyChangedProviderSliceAndSkipsHeaderAndSiblings() {
        val snapshot = AccountFailoverSnapshot(
            policies = persistentMapOf(
                AccountFailoverProvider.CLAUDE to ProviderFailoverPolicyData(false, persistentListOf("acc-c1")),
                AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(false, persistentListOf("acc-x1", "acc-x2")),
                AccountFailoverProvider.AGY to ProviderFailoverPolicyData(false, persistentListOf("acc-a1")),
            ),
            accounts = persistentListOf(
                ProviderAccountItem("acc-c1", AccountFailoverProvider.CLAUDE, "Claude 1", "subscription_cli", true, 0),
                ProviderAccountItem("acc-x1", AccountFailoverProvider.CODEX, "Codex 1", "subscription_cli", true, 0),
                ProviderAccountItem("acc-x2", AccountFailoverProvider.CODEX, "Codex 2", "subscription_cli", true, 1),
                ProviderAccountItem("acc-a1", AccountFailoverProvider.AGY, "Agy 1", "subscription_cli", true, 0),
            ),
        )
        var uiState by mutableStateOf(
            AccountFailoverUiState(slices = AccountFailoverProjection.buildSlices(snapshot)),
        )
        val counts = mutableMapOf<String, Int>()
        val observer: (String) -> Unit = { key ->
            counts[key] = (counts[key] ?: 0) + 1
        }
        val noopRetry: () -> Unit = {}
        val noopToggle: (AccountFailoverProvider, Boolean) -> Unit = { _, _ -> }
        val noopMove: (AccountFailoverProvider, String, Int) -> Unit = { _, _, _ -> }
        val noopId: (AccountFailoverProvider, String) -> Unit = { _, _ -> }

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                CompositionLocalProvider(LocalAccountFailoverComposeObserver provides observer) {
                    AccountFailoverSectionPanel(
                        stateProvider = { uiState },
                        onRetryLoad = noopRetry,
                        onToggleAutoSwitch = noopToggle,
                        onMoveBackup = noopMove,
                        onAddBackup = noopId,
                        onRemoveBackup = noopId,
                    )
                }
            }
        }
        composeRule.waitForIdle()
        assertEquals(1, counts["header"])
        assertEquals(1, counts["provider:claude"])
        assertEquals(1, counts["provider:codex"])
        assertEquals(1, counts["provider:agy"])

        val toggledSnapshot = snapshot.copy(
            policies = mapOf(
                AccountFailoverProvider.CLAUDE to ProviderFailoverPolicyData(false, persistentListOf("acc-c1")),
                AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(true, persistentListOf("acc-x1", "acc-x2")),
                AccountFailoverProvider.AGY to ProviderFailoverPolicyData(false, persistentListOf("acc-a1")),
            ).toImmutableMap(),
        )
        uiState = uiState.copy(slices = AccountFailoverProjection.buildSlices(toggledSnapshot))
        composeRule.waitForIdle()

        assertEquals(1, counts["header"])
        assertEquals(1, counts["provider:claude"])
        assertEquals(2, counts["provider:codex"])
        assertEquals(1, counts["provider:agy"])

        val reorderedSnapshot = toggledSnapshot.copy(
            policies = mapOf(
                AccountFailoverProvider.CLAUDE to ProviderFailoverPolicyData(false, persistentListOf("acc-c1")),
                AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(true, persistentListOf("acc-x2", "acc-x1")),
                AccountFailoverProvider.AGY to ProviderFailoverPolicyData(false, persistentListOf("acc-a1")),
            ).toImmutableMap(),
        )
        uiState = uiState.copy(slices = AccountFailoverProjection.buildSlices(reorderedSnapshot))
        composeRule.waitForIdle()

        assertEquals(1, counts["header"])
        assertEquals(1, counts["provider:claude"])
        assertEquals(3, counts["provider:codex"])
        assertEquals(1, counts["provider:agy"])
    }

    @Test
    fun failoverToastAndLimitNoticeCopyRenderAndParseRealtimeEvents() = runTest {
        val rawFrame = """
            {"type":"events","events":[
              {"seq":10,"type":"provider.failover","payload":{
                "scope":"session","reason":"usage_limit_reached",
                "from":{"provider":"codex","accountId":"acc-x1","accountLabel":"Codex 주계정"},
                "to":{"provider":"codex","accountId":"acc-x2","accountLabel":"Codex 백업"},
                "resetsAt":"2026-12-06T18:00:00Z","targetId":"s1"
              }},
              {"seq":11,"type":"provider.limit_reached","payload":{
                "sessionId":"s1","provider":"codex","message":"limit",
                "resetsAt":"2026-12-06T18:00:00Z","allBackupsLimited":true
              }}
            ]}
        """.trimIndent()
        val parsed = DeskRealtimeEventParser.parseFrame(rawFrame, fallbackNowMs = 100L)
        assertEquals(2, parsed.size)
        val failover = parsed[0] as DeskRealtimeEvent.ProviderFailover
        val limit = parsed[1] as DeskRealtimeEvent.ProviderLimitReached

        var openSettingsClicks = 0
        var dismissClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp)) {
                    FailoverToastBanner(
                        event = failover,
                        onOpenSettings = { openSettingsClicks += 1 },
                        onDismiss = { dismissClicks += 1 },
                    )
                    LimitNoticeDialog(
                        notice = limit,
                        onEnableAutoSwitch = {},
                        onOpenSettings = {},
                        onDismiss = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText(FailoverNoticeCopy.FAILOVER_TOAST_TITLE).assertIsDisplayed()
        composeRule.onNodeWithText(FailoverNoticeCopy.allBackupsLimitedTitle("Codex")).assertIsDisplayed()
        composeRule.onNodeWithText(
            FailoverNoticeCopy.allBackupsLimitedBody("Codex", "2026-12-06T18:00:00Z"),
        ).assertIsDisplayed()
        composeRule.onAllNodesWithText(FailoverNoticeCopy.OPEN_SETTINGS_LABEL).let { nodes ->
            assertTrue(nodes.fetchSemanticsNodes().isNotEmpty())
        }
        assertNotNull(failover.toAccountLabel)
        assertNull(limit.recommendedBackupAccountId)
    }

    @Test
    fun concurrentPatchesMergePerProviderAndResetAndLimitRecommendationWork() = runTest {
        val claudeGate = kotlinx.coroutines.CompletableDeferred<Unit>()
        val codexGate = kotlinx.coroutines.CompletableDeferred<Unit>()
        val patchLogs = mutableListOf<Triple<AccountFailoverProvider, Boolean?, List<String>?>>()
        val gatedRepo = object : AccountFailoverRepository {
            private val state = linkedMapOf(
                AccountFailoverProvider.CLAUDE to ProviderFailoverPolicyData(false, persistentListOf("acc-c1")),
                AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(false, persistentListOf("acc-x1")),
                AccountFailoverProvider.AGY to ProviderFailoverPolicyData(false, persistentListOf()),
            )
            override suspend fun load(): Result<AccountFailoverSnapshot> = Result.success(AccountFailoverSnapshot(state.toImmutableMap(), persistentListOf()))
            override suspend fun patchPolicy(provider: AccountFailoverProvider, autoSwitchOnLimit: Boolean?, backupAccountIds: List<String>?): Result<ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData>> {
                patchLogs += Triple(provider, autoSwitchOnLimit, backupAccountIds)
                if (provider == AccountFailoverProvider.CLAUDE) claudeGate.await()
                if (provider == AccountFailoverProvider.CODEX) codexGate.await()
                val snapshotBefore = state.toMutableMap()
                val prev = state[provider] ?: ProviderFailoverPolicyData()
                val updated = ProviderFailoverPolicyData(autoSwitchOnLimit ?: prev.autoSwitchOnLimit, backupAccountIds?.toImmutableList() ?: prev.backupAccountIds)
                state[provider] = updated
                snapshotBefore[provider] = updated
                return Result.success(snapshotBefore.toImmutableMap())
            }
        }
        val (vm, _) = makeViewModel(repo = gatedRepo)
        vm.loadAccountFailover()
        advanceUntilIdle()

        vm.setAutoSwitchOnLimit(AccountFailoverProvider.CLAUDE, true)
        vm.setAutoSwitchOnLimit(AccountFailoverProvider.CODEX, true)
        codexGate.complete(Unit)
        advanceUntilIdle()
        assertTrue(vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CODEX }.autoSwitchOnLimit)

        claudeGate.complete(Unit)
        advanceUntilIdle()
        assertTrue(vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CLAUDE }.autoSwitchOnLimit)
        assertTrue(vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CODEX }.autoSwitchOnLimit)

        val noticeWithRec = DeskRealtimeEvent.ProviderLimitReached(
            sessionId = "s2", projectId = null, provider = "agy", model = null, accountId = "acc-a0", accountLabel = null,
            resetsAt = null, allBackupsLimited = false, recommendedBackupAccountId = "acc-a1", recommendedBackupAccountLabel = "Agy 1",
            message = "limit", lastPrompt = null, timestampEpochMs = 200L,
        )
        vm.enableAutoSwitchFromLimitNotice(noticeWithRec)
        advanceUntilIdle()
        assertEquals(Triple(AccountFailoverProvider.AGY, true, listOf("acc-a1")), patchLogs.last())

        vm.resetAccountFailoverForConnectionChange()
        assertTrue(vm.accountFailover.value.slices.all { !it.autoSwitchOnLimit && it.backupAccounts.isEmpty() })
        assertNull(vm.activeFailoverToast.value)
        assertNull(vm.activeLimitNotice.value)
    }

    @Test
    fun limitNoticeBeforeLoadOmitsBackupsAndDelayedHostAPatchAfterResetIsIgnored() = runTest {
        val hostAPatchGate = kotlinx.coroutines.CompletableDeferred<Unit>()
        val hostAFailGate = kotlinx.coroutines.CompletableDeferred<Unit>()
        val hostBPatchGate = kotlinx.coroutines.CompletableDeferred<Unit>()
        val patchLogs = mutableListOf<Triple<AccountFailoverProvider, Boolean?, List<String>?>>()
        var codexAttempts = 0
        val repo = object : AccountFailoverRepository {
            override suspend fun load(): Result<AccountFailoverSnapshot> = Result.success(
                AccountFailoverSnapshot(
                    policies = persistentMapOf(
                        AccountFailoverProvider.AGY to ProviderFailoverPolicyData(false, persistentListOf()),
                    ),
                    accounts = persistentListOf(
                        ProviderAccountItem("acc-a1", AccountFailoverProvider.AGY, "Agy 1", "subscription_cli", true, 0),
                        ProviderAccountItem("acc-old", AccountFailoverProvider.CODEX, "Old", "subscription_cli", true, 0),
                        ProviderAccountItem("acc-new", AccountFailoverProvider.CODEX, "New", "subscription_cli", true, 1),
                    ),
                ),
            )
            override suspend fun patchPolicy(
                provider: AccountFailoverProvider,
                autoSwitchOnLimit: Boolean?,
                backupAccountIds: List<String>?,
            ): Result<ImmutableMap<AccountFailoverProvider, ProviderFailoverPolicyData>> {
                patchLogs += Triple(provider, autoSwitchOnLimit, backupAccountIds)
                if (provider == AccountFailoverProvider.CLAUDE) {
                    hostAFailGate.await()
                    return Result.failure(IllegalStateException("stale host A error"))
                }
                if (provider == AccountFailoverProvider.CODEX) {
                    codexAttempts += 1
                    if (codexAttempts == 1) {
                        hostAPatchGate.await()
                        return Result.success(persistentMapOf(AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(true, persistentListOf("acc-old"))))
                    }
                    hostBPatchGate.await()
                    return Result.success(persistentMapOf(AccountFailoverProvider.CODEX to ProviderFailoverPolicyData(false, persistentListOf("acc-new"))))
                }
                return Result.success(
                    persistentMapOf(
                        provider to ProviderFailoverPolicyData(autoSwitchOnLimit ?: false, backupAccountIds?.toImmutableList() ?: persistentListOf("server-kept")),
                    ),
                )
            }
        }
        val (vm, _) = makeViewModel(repo = repo)
        val agyNotice = DeskRealtimeEvent.ProviderLimitReached(
            sessionId = "s1", projectId = null, provider = "agy", model = null, accountId = "acc-a0",
            accountLabel = null, resetsAt = null, allBackupsLimited = false,
            recommendedBackupAccountId = "acc-a1", recommendedBackupAccountLabel = "Agy 1",
            message = "limit", lastPrompt = null, timestampEpochMs = 100L,
        )

        vm.enableAutoSwitchFromLimitNotice(agyNotice)
        advanceUntilIdle()
        assertEquals(Triple(AccountFailoverProvider.AGY, true, null), patchLogs.last())

        vm.setAutoSwitchOnLimit(AccountFailoverProvider.CODEX, true)
        vm.setAutoSwitchOnLimit(AccountFailoverProvider.CLAUDE, true)
        testDispatcher.scheduler.runCurrent()

        vm.resetAccountFailoverForConnectionChange()
        vm.loadAccountFailover()
        advanceUntilIdle()
        vm.setAutoSwitchOnLimit(AccountFailoverProvider.CODEX, false)
        testDispatcher.scheduler.runCurrent()

        hostAPatchGate.complete(Unit)
        hostAFailGate.complete(Unit)
        advanceUntilIdle()
        val midCodex = vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CODEX }
        val midClaude = vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CLAUDE }
        assertTrue(midCodex.isSaving)
        assertTrue(midCodex.backupAccounts.isEmpty())
        assertNull(midClaude.errorMessage)

        hostBPatchGate.complete(Unit)
        advanceUntilIdle()
        val finalCodex = vm.accountFailover.value.slices.first { it.provider == AccountFailoverProvider.CODEX }
        assertFalse(finalCodex.isSaving)
        assertFalse(finalCodex.autoSwitchOnLimit)
        assertEquals(listOf("acc-new"), finalCodex.backupAccounts.map { it.id })

        vm.enableAutoSwitchFromLimitNotice(agyNotice)
        advanceUntilIdle()
        assertEquals(Triple(AccountFailoverProvider.AGY, true, listOf("acc-a1")), patchLogs.last())
    }
}
