package com.agentflow.mobile

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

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
        compose.onNodeWithText("기본 모델").performClick()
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
}
