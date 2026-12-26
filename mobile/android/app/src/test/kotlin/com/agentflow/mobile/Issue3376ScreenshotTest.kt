package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StarterIssueItem
import com.agentflow.mobile.core.model.StarterIssueReasonKind
import com.agentflow.mobile.core.model.StarterIssuesListResult
import com.agentflow.mobile.core.model.StarterIssuesStatus
import com.agentflow.mobile.ui.screens.ProjectEditor
import com.agentflow.mobile.ui.screens.ProjectForm
import java.io.File
import java.io.FileOutputStream
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h740dp-xhdpi")
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class Issue3376ScreenshotTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun startProjectEditorRendersStarterIssuesAndCaptures320dpLightAndDark() {
        val project = RegisteredProject(
            projectId = "proj-3376",
            name = "AgentFlow",
            path = "/workspace/agentflow",
        )
        val issues = StarterIssuesListResult(
            status = StarterIssuesStatus.OK,
            repo = "chonamdoo/agentflow-desk",
            items = listOf(
                StarterIssueItem(
                    repo = "chonamdoo/agentflow-desk",
                    number = 142L,
                    title = "재시도 버튼 오류 문구 정리",
                    state = "open",
                    reasonKind = StarterIssueReasonKind.NEEDS_CONFIRMATION,
                    lastActivityAt = "2026-12-26T12:00:00Z",
                ),
                StarterIssueItem(
                    repo = "chonamdoo/agentflow-desk",
                    number = 143L,
                    title = "브라우저 로그인 벽 닫힘 동기화",
                    state = "open",
                    reasonKind = StarterIssueReasonKind.FAILED_WORK,
                    lastActivityAt = "2026-12-26T12:10:00Z",
                ),
            ),
        )
        var darkTheme by mutableStateOf(false)
        var hostView: View? = null

        compose.setContent {
            AgentFlowTheme(darkTheme = darkTheme) {
                ProvideNaraSheetHost {
                    hostView = LocalView.current
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .background(AgentFlowTokens.colors.bg),
                    ) {
                        ProjectEditor(
                            form = ProjectForm.START,
                            project = project,
                            session = null,
                            writable = true,
                            busy = false,
                            error = null,
                            onModels = { Result.success(emptyList()) },
                            loadVision = { Result.success("") },
                            onClose = {},
                            submit = {},
                            onLoadStarterIssues = { issues },
                        )
                    }
                }
            }
        }
        compose.waitUntil(5_000L) {
            compose.waitForIdle()
            compose.onAllNodesWithText("재시도 버튼 오류 문구 정리", substring = true).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("재시도 버튼 오류 문구 정리", substring = true).assertIsDisplayed()

        val dirPath = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dirPath)
        savePng(renderView { hostView }, File(outDir, "issue-3376-start-light-320.png"))
        compose.runOnIdle { darkTheme = true }
        compose.waitForIdle()
        savePng(renderView { hostView }, File(outDir, "issue-3376-start-dark-320.png"))
    }

    private fun renderView(provider: () -> View?): Bitmap {
        compose.waitForIdle()
        val dialogView = ShadowDialog.getLatestDialog()?.window?.decorView
            ?.takeIf { it.isShown && it.width > 0 && it.height > 0 }
        val view = dialogView ?: requireNotNull(provider()).rootView
        val width = view.width.coerceAtLeast(1)
        val height = view.height.coerceAtLeast(1)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        return bitmap
    }

    private fun savePng(bitmap: Bitmap, target: File) {
        target.parentFile?.mkdirs()
        FileOutputStream(target).use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }
}
