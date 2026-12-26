package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import java.io.File
import kotlinx.collections.immutable.persistentListOf
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
class SearchHitJumpScreenshotTest {
    @get:Rule
    val compose = createComposeRule()

    private fun baseState(
        resumesAtMessageId: String? = "m-recent",
        hasEarlierTurns: Boolean = true,
    ) = ProjectSessionUiState(
        sessionId = "s-1",
        projectName = "책방",
        session = ProjectSessionSummary(
            sessionId = "s-1",
            projectId = "p-1",
            title = "긴 대화",
            status = "completed",
        ),
        messages = persistentListOf(
            ProjectSessionMessage("m-old", BotChatRole.USER, "찾을바늘 첫 지시"),
            ProjectSessionMessage("m-old-reply", BotChatRole.ASSISTANT, "이전 답을 확인했어요."),
            ProjectSessionMessage("m-recent", BotChatRole.USER, "최근에 이어서 물어본 말"),
            ProjectSessionMessage("m-recent-reply", BotChatRole.ASSISTANT, "가장 최근 답변이에요."),
        ),
        resumesAtMessageId = resumesAtMessageId,
        hasEarlierTurns = hasEarlierTurns,
    )

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun searchJumpWindowRendersAndCapturesLightAndDarkAt320dp() {
        var darkTheme by mutableStateOf(false)
        var captureView: View? = null
        compose.setContent {
            captureView = LocalView.current.rootView
            AgentFlowTheme(darkTheme = darkTheme) {
                Surface(color = AgentFlowTokens.colors.bg) {
                    ProjectSessionScreen(
                        state = baseState(),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        focusItemId = "m-old",
                    )
                }
            }
        }
        compose.onNodeWithText("찾을바늘 첫 지시").assertIsDisplayed()
        compose.onNodeWithText("중간 대화는 생략했어요").assertIsDisplayed()

        val dirPath = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val dir = File(dirPath)
        dir.mkdirs()
        listOf(false to "search-jump-light-320.png", true to "search-jump-dark-320.png").forEach { (isDark, fileName) ->
            compose.runOnIdle { darkTheme = isDark }
            compose.waitForIdle()
            compose.runOnIdle {
                val view = requireNotNull(captureView)
                val bitmap = Bitmap.createBitmap(
                    view.width.coerceAtLeast(1),
                    view.height.coerceAtLeast(1),
                    Bitmap.Config.ARGB_8888,
                )
                view.draw(Canvas(bitmap))
                File(dir, fileName).outputStream().use { out ->
                    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
            }
        }
    }

    @Test
    fun topBannerShowsWhenWindowHasEarlierTurns() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(color = AgentFlowTokens.colors.bg) {
                    ProjectSessionScreen(
                        state = baseState().copy(messages = persistentListOf()),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        focusItemId = null,
                    )
                }
            }
        }
        compose.onNodeWithText("찾은 메시지와 최근 대화만 불러왔어요.").assertIsDisplayed()
    }

    @Test
    fun missingFocusedSearchHitShowsNotice() {
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Surface(color = AgentFlowTokens.colors.bg) {
                    ProjectSessionScreen(
                        state = baseState(resumesAtMessageId = null, hasEarlierTurns = false),
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        focusItemId = "m-missing",
                    )
                }
            }
        }
        compose.onNodeWithText("찾은 메시지를 보여 드릴 수 없어요").assertExists()
    }
}
