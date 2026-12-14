package com.agentflow.mobile.e2e

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import com.agentflow.mobile.MainActivity
import org.junit.Rule
import org.junit.Test

class UpdateSettingsRealServerE2eTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    @Test
    fun pairedServerVersionAndInstallBlockSurviveRefresh() {
        val args = InstrumentationRegistry.getArguments()
        val uri = requireNotNull(args.getString("afdesk_pair_uri")?.takeIf { it.isNotBlank() })
        val version = requireNotNull(args.getString("afdesk_server_version")?.takeIf { it.isNotBlank() })
        val context = ApplicationProvider.getApplicationContext<Context>()
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse(uri), context, MainActivity::class.java)
        ActivityScenario.launch<MainActivity>(intent).use {
            val menu = hasContentDescription("빠른 메뉴 열기")
            val steps = listOf("코드가 같습니다", "호스트 확인하고 연결", "이 권한으로 연결", "생체 인증 없이 완료", "완료", "홈으로")
            compose.waitUntil(45_000L) {
                if (exists(menu)) return@waitUntil true
                steps.firstOrNull { exists(hasText(it)) }?.let { label ->
                    compose.onAllNodes(hasText(label)).onFirst().performClick()
                    compose.waitForIdle()
                }
                false
            }
            compose.onNode(menu).performClick()
            compose.waitUntil(10_000L) { exists(hasText("설정")) }
            compose.onNode(hasText("설정")).performClick()
            compose.waitUntil(10_000L) { exists(hasText("일반")) }
            val list = hasScrollToIndexAction()
            val devices = hasText("기기 · 업데이트")
            compose.onNode(list).performScrollToNode(devices)
            compose.onNode(devices).performClick()
            val app = hasTestTag("update-android-app-card")
            compose.onNode(list).performScrollToNode(app)
            compose.onNode(hasAnyAncestor(app) and hasText("스토어 관리")).performScrollTo().assertIsDisplayed()
            verifyServer(version)
            compose.onNodeWithTag("update-refresh-check-btn").performScrollTo().assertIsEnabled().performClick()
            verifyServer(version)
        }
    }

    private fun exists(matcher: SemanticsMatcher) = compose.onAllNodes(matcher).fetchSemanticsNodes().isNotEmpty()

    private fun verifyServer(version: String) {
        val server = hasAnyAncestor(hasTestTag("update-server-card"))
        compose.waitUntil(20_000L) {
            exists(server and hasText("설치 출처")) && exists(hasTestTag("update-refresh-check-btn") and isEnabled())
        }
        compose.onNodeWithTag("update-server-load-error").assertDoesNotExist()
        compose.onNode(server and hasText(version)).performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("update-server-remote-blocked").performScrollTo().assertIsDisplayed()
    }
}
