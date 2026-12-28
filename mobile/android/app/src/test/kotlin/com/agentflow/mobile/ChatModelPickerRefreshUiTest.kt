package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ModelServiceTier
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.ChatModelPickerChips
import com.agentflow.mobile.ui.components.ChatModelPickerContent
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import java.io.File
import java.io.FileOutputStream
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ChatModelPickerRefreshUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val unseenDirectory = ProviderDirectory(
        persistentListOf(ProviderEntry(ProviderId("nova-local"), "노바 로컬", usesLogin = false)),
    )

    private val initialModel = ChatModelOption(
        accountId = "host:nova-local",
        provider = "nova-local",
        model = "nova-1",
        label = "Nova 1",
        providerLabel = "노바 로컬",
    )

    @Test
    fun failedRefreshKeepsPreviousListAndPreventsDoubleTap() {
        val gate = CompletableDeferred<List<Pair<String, String?>>>()
        val calls = AtomicInteger(0)
        val seenIds = mutableListOf<String>()

        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides unseenDirectory) {
                    ChatModelPicker(
                        threadId = "s-1",
                        selected = null,
                        enabled = true,
                        onLoad = { Result.success(listOf(initialModel)) },
                        onSelect = {},
                        onRefreshModels = { ids, _ ->
                            seenIds += ids
                            calls.incrementAndGet()
                            gate.await()
                        },
                    )
                }
            }
        }
        compose.onNodeWithText("자동").performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("Nova 1").fetchSemanticsNodes().isNotEmpty()
        }

        compose.onNodeWithTag("model-picker-refresh-all")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("불러오는 중…").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-refresh-all").assertIsNotEnabled()
        compose.onNodeWithTag("model-picker-refresh-all").performClick()
        assertEquals(1, calls.get())
        assertEquals(listOf("nova-local"), seenIds)

        gate.complete(listOf("노바 로컬" to "CLI 없음"))
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("노바 로컬 모델 목록을 다시 불러오지 못했어요 · CLI 없음")
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        compose.onNodeWithText("Nova 1").assertIsDisplayed()
    }

    @Test
    fun partialSuccessReloadsCatalogAndReportsFailedProvider() {
        val multiDirectory = ProviderDirectory(
            persistentListOf(
                ProviderEntry(ProviderId("alpha-local"), "알파 로컬", usesLogin = false),
                ProviderEntry(ProviderId("beta-local"), "베타 로컬", usesLogin = false),
            ),
        )
        val refreshedModel = ChatModelOption(
            accountId = "host:alpha-local",
            provider = "alpha-local",
            model = "alpha-2",
            label = "Alpha 2",
            providerLabel = "알파 로컬",
        )
        val loadCount = AtomicInteger(0)

        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides multiDirectory) {
                    ChatModelPicker(
                        threadId = "s-2",
                        selected = null,
                        enabled = true,
                        onLoad = {
                            if (loadCount.incrementAndGet() == 1) {
                                Result.success(emptyList())
                            } else {
                                Result.success(listOf(refreshedModel))
                            }
                        },
                        onSelect = {},
                        onRefreshModels = { ids, _ ->
                            assertEquals(listOf("alpha-local", "beta-local"), ids)
                            listOf("베타 로컬" to "시간 초과")
                        },
                    )
                }
            }
        }
        compose.onNodeWithText("자동").performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("모든 모델 다시 불러오기").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-refresh-all")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("Alpha 2").fetchSemanticsNodes().isNotEmpty() &&
                compose.onAllNodesWithText("베타 로컬 모델 목록을 다시 불러오지 못했어요 · 시간 초과")
                    .fetchSemanticsNodes()
                    .isNotEmpty()
        }
        assertEquals(2, loadCount.get())
    }

    @Test
    fun closeAndReopenDuringRefreshCancelsInFlightAndReloadsCleanly() {
        val gate = CompletableDeferred<List<Pair<String, String?>>>()
        val loadCount = AtomicInteger(0)
        val refreshCount = AtomicInteger(0)

        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides unseenDirectory) {
                    ChatModelPicker(
                        threadId = "s-reopen",
                        selected = null,
                        enabled = true,
                        onLoad = {
                            loadCount.incrementAndGet()
                            Result.success(listOf(initialModel))
                        },
                        onSelect = {},
                        onRefreshModels = { _, _ ->
                            refreshCount.incrementAndGet()
                            gate.await()
                        },
                    )
                }
            }
        }
        compose.onNodeWithText("자동").performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("Nova 1").fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals(1, loadCount.get())

        compose.onNodeWithTag("model-picker-refresh-all")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("불러오는 중…").fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals(1, refreshCount.get())

        compose.onNodeWithContentDescription("닫기")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithTag("model-picker-refresh-all").fetchSemanticsNodes().isEmpty()
        }

        compose.onNodeWithContentDescription("모델 선택", substring = true).performClick()
        compose.waitUntil(5_000) {
            loadCount.get() == 2 &&
                compose.onAllNodesWithText("Nova 1").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-refresh-all").assertIsEnabled()

        gate.complete(listOf("노바 로컬" to "취소 전 오류"))
        compose.waitForIdle()
        assertEquals(2, loadCount.get())
        assertTrue(
            compose.onAllNodesWithText("노바 로컬 모델 목록을 다시 불러오지 못했어요 · 취소 전 오류")
                .fetchSemanticsNodes()
                .isEmpty(),
        )
    }

    @Test
    fun selectionChangedDuringRefreshIsNotOverwrittenByStaleSelection() {
        val modelA = ChatModelOption(
            accountId = "host:nova-local",
            provider = "nova-local",
            model = "nova-1",
            label = "Nova 1",
            providerLabel = "노바 로컬",
            efforts = listOf("low", "high"),
            effort = "low",
        )
        val modelB = ChatModelOption(
            accountId = "host:nova-local",
            provider = "nova-local",
            model = "nova-2",
            label = "Nova 2",
            providerLabel = "노바 로컬",
            efforts = listOf("medium", "high"),
            effort = "high",
        )
        val refreshedModelB = modelB.copy(efforts = listOf("medium"), effort = null)
        val gate = CompletableDeferred<List<Pair<String, String?>>>()
        val loadCount = AtomicInteger(0)
        var selectedState by mutableStateOf<ChatModelOption?>(modelA)
        val selections = mutableListOf<ChatModelOption?>()

        compose.setContent {
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides unseenDirectory) {
                    ChatModelPicker(
                        threadId = "s-stale",
                        selected = selectedState,
                        enabled = true,
                        onLoad = {
                            if (loadCount.incrementAndGet() == 1) {
                                Result.success(listOf(modelA, modelB))
                            } else {
                                Result.success(listOf(modelA, refreshedModelB))
                            }
                        },
                        onSelect = { next ->
                            selections += next
                            selectedState = next
                        },
                        onRefreshModels = { _, _ -> gate.await() },
                    )
                }
            }
        }
        compose.onNodeWithText("Nova 1").performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("Nova 2").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-refresh-all")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("불러오는 중…").fetchSemanticsNodes().isNotEmpty()
        }

        compose.runOnIdle { selectedState = modelB }
        compose.waitForIdle()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithContentDescription("Nova 2", substring = true)
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        compose.runOnIdle { gate.complete(emptyList()) }
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("노바 로컬 모델 목록을 다시 불러왔어요.")
                .fetchSemanticsNodes()
                .isNotEmpty()
        }
        assertEquals(listOf(modelB.copy(efforts = listOf("medium"), effort = null, clearEffort = true)), selections)
        assertEquals("nova-2", selectedState?.model)
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
    fun captureRefreshModelsScreenshotsAt320dp() {
        val dirProp = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() }
        val outDir = dirProp?.let { File(it).apply { mkdirs() } }
        var darkTheme by mutableStateOf(false)
        val twoProviders = ProviderDirectory(
            persistentListOf(
                ProviderEntry(ProviderId("alpha-local"), "알파 로컬", usesLogin = false),
                ProviderEntry(ProviderId("beta-local"), "베타 로컬", usesLogin = false),
            ),
        )
        val models = listOf(
            ChatModelOption(
                accountId = "host:alpha-local",
                provider = "alpha-local",
                model = "alpha-1",
                label = "Alpha 1",
                providerLabel = "알파 로컬",
            ),
            ChatModelOption(
                accountId = "host:beta-local",
                provider = "beta-local",
                model = "beta-1",
                label = "Beta 1",
                providerLabel = "베타 로컬",
            ),
        )

        fun saveSheetPng(fileName: String) {
            val targetDir = outDir ?: return
            compose.waitForIdle()
            val decor = requireNotNull(ShadowDialog.getLatestDialog()?.window?.decorView)
            val width = decor.width.takeIf { it > 0 } ?: decor.measuredWidth
            val height = decor.height.takeIf { it > 0 } ?: decor.measuredHeight
            if (width <= 0 || height <= 0) {
                decor.measure(
                    View.MeasureSpec.makeMeasureSpec(640, View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.makeMeasureSpec(1480, View.MeasureSpec.AT_MOST),
                )
                decor.layout(0, 0, decor.measuredWidth, decor.measuredHeight)
            }
            val drawW = decor.width.coerceAtLeast(1)
            val drawH = decor.height.coerceAtLeast(1)
            val bitmap = Bitmap.createBitmap(drawW, drawH, Bitmap.Config.ARGB_8888)
            decor.draw(Canvas(bitmap))
            FileOutputStream(File(targetDir, fileName)).use { stream ->
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
            }
        }

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                CompositionLocalProvider(LocalProviderDirectory provides twoProviders) {
                    ChatModelPicker(
                        threadId = "s-shot",
                        selected = models.first(),
                        enabled = true,
                        onLoad = { Result.success(models) },
                        onSelect = {},
                        onRefreshModels = { _, _ -> emptyList() },
                    )
                }
            }
        }
        compose.onNodeWithText("Alpha 1").performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithText("모든 모델 다시 불러오기").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-refresh-all").assertIsDisplayed()
        compose.onAllNodesWithText("Alpha 1", substring = true).onFirst().assertIsDisplayed()
        compose.onNodeWithTag("model-picker-tab-beta-local").performClick()
        compose.onNodeWithText("Beta 1").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-tab-alpha-local").performClick()
        saveSheetPng("model-picker-refresh-light-320.png")

        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        compose.onNodeWithTag("model-picker-refresh-all").assertIsDisplayed()
        compose.onNodeWithText("모든 모델 다시 불러오기").assertIsDisplayed()
        saveSheetPng("model-picker-refresh-dark-320.png")
    }

    @Test
    fun speedSectionFollowsCapabilitiesAndShowFlag() {
        val modelWithTiers = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            efforts = listOf("low", "high"),
            serviceTiers = listOf(
                ModelServiceTier(id = "fast", label = "Fast", description = "2배 속도 · 사용량 증가"),
                ModelServiceTier(id = "ultrafast", label = "Ultra", description = "가장 빠른 응답"),
            ),
        )
        val modelWithoutTiers = ChatModelOption(
            accountId = "acc-2",
            provider = "provider-b",
            model = "model-b",
            label = "Model B",
            efforts = listOf("medium"),
        )
        var selected by mutableStateOf<ChatModelOption?>(modelWithTiers)
        var showServiceTier by mutableStateOf(true)
        var picked: ChatModelOption? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    val snackbar = remember { SnackbarHostState() }
                    ChatModelPickerContent(
                        result = Result.success(listOf(modelWithTiers, modelWithoutTiers)),
                        selected = selected,
                        currentModel = null,
                        permission = null,
                        refresh = null,
                        retryEnabled = true,
                        snackbar = snackbar,
                        onRetry = {},
                        onSelectModel = { picked = it },
                        onSelectEffort = { picked = it },
                        onBack = {},
                        showServiceTier = showServiceTier,
                    )
                }
            }
        }

        compose.onNodeWithTag("model-picker-speed").assertIsDisplayed().performClick()
        compose.onNodeWithTag("model-picker-speed-option-standard").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-fast").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-ultrafast").assertIsDisplayed()
        compose.onNodeWithTag("model-picker-speed-option-ultrafast").performClick()
        assertEquals("ultrafast", picked?.serviceTier)

        compose.runOnIdle { selected = modelWithoutTiers }
        compose.onAllNodesWithTag("model-picker-speed").assertCountEquals(0)

        compose.runOnIdle {
            selected = modelWithTiers
            showServiceTier = false
        }
        compose.onAllNodesWithTag("model-picker-speed").assertCountEquals(0)
    }

    @Test
    fun reopenedSessionDisplaysCurrentServiceTierInPillAndAllowsReset() {
        val modelWithTiers = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "model-a",
            label = "Model A",
            serviceTiers = listOf(
                ModelServiceTier(id = "fast", label = "Fast", description = "2배 속도 · 사용량 증가"),
            ),
        )
        var selected by mutableStateOf<ChatModelOption?>(null)
        var currentTier by mutableStateOf<String?>("fast")

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    ChatModelPicker(
                        threadId = "s-tier",
                        selected = selected,
                        currentModel = "model-a",
                        currentServiceTier = currentTier,
                        enabled = true,
                        showEffortChip = false,
                        onLoad = { Result.success(listOf(modelWithTiers)) },
                        onSelect = { selected = it },
                    )
                }
            }
        }

        compose.onNodeWithText("· 빠름").assertIsDisplayed().performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodesWithTag("model-picker-speed").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-speed")
            .assertIsDisplayed()
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(5_000) {
            compose.onAllNodesWithTag("model-picker-speed-option-standard").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-speed-option-standard")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertTrue(selected?.clearServiceTier == true)
        compose.onAllNodesWithText("· 빠름").assertCountEquals(0)

        compose.runOnIdle {
            selected = null
            currentTier = "standard"
        }
        compose.onAllNodesWithText("· 빠름").assertCountEquals(0)
    }

    @Test
    fun composerPillShowsSpeedSuffixOnlyWhenNonStandard() {
        var model by mutableStateOf(
            ChatModelOption(
                accountId = "acc-1",
                provider = "provider-a",
                model = "model-a",
                label = "Model A",
                serviceTiers = listOf(ModelServiceTier(id = "fast", label = "Fast")),
                serviceTier = "fast",
            ),
        )
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    ChatModelPickerChips(
                        selected = model,
                        enabled = true,
                        showEffortChip = false,
                        onOpenModel = {},
                        onOpenEffort = {},
                    )
                }
            }
        }
        compose.onNodeWithText("· 빠름").assertIsDisplayed()

        compose.runOnIdle { model = model.withServiceTier(null) }
        compose.onAllNodesWithText("· 빠름").assertCountEquals(0)
    }

    @Test
    fun sameModelNameAcrossAccountsOrProvidersDoesNotBleedServiceTiers() {
        val providerAFast = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-a",
            model = "shared-model",
            label = "Provider A Shared",
            serviceTiers = listOf(ModelServiceTier(id = "fast", label = "Fast")),
        )
        val providerBNoTier = ChatModelOption(
            accountId = "acc-1",
            provider = "provider-b",
            model = "shared-model",
            label = "Provider B Shared",
        )
        var currentProvider by mutableStateOf<String?>("provider-b")
        var currentAccountId by mutableStateOf<String?>("acc-1")
        var selected by mutableStateOf<ChatModelOption?>(null)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CompositionLocalProvider(LocalProviderDirectory provides testProviders) {
                    val snackbar = remember { SnackbarHostState() }
                    ChatModelPickerContent(
                        result = Result.success(listOf(providerAFast, providerBNoTier)),
                        selected = selected,
                        currentModel = "shared-model",
                        currentProvider = currentProvider,
                        currentAccountId = currentAccountId,
                        permission = null,
                        refresh = null,
                        retryEnabled = true,
                        snackbar = snackbar,
                        onRetry = {},
                        onSelectModel = {},
                        onSelectEffort = {},
                        onBack = {},
                    )
                }
            }
        }

        compose.onAllNodesWithTag("model-picker-speed").assertCountEquals(0)

        compose.runOnIdle {
            currentProvider = "provider-a"
            currentAccountId = "acc-1"
        }
        compose.onNodeWithTag("model-picker-speed").assertIsDisplayed()

        compose.runOnIdle {
            selected = providerBNoTier
        }
        compose.onAllNodesWithTag("model-picker-speed").assertCountEquals(0)
    }
}
