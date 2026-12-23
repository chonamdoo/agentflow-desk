package com.agentflow.mobile.e2e

import android.speech.tts.TextToSpeech
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import java.io.File
import java.security.Security
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowTextToSpeech

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ReadAloudShellServerTest : WiringServerCase() {
    private fun answerWith(text: String) = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "/bin/sleep 2",
            "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"msg-1\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$text\"}]}}'",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"$text\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    private fun spoken(): String? {
        val engine = shadowOf(ShadowTextToSpeech.getLastTextToSpeechInstance())
        engine.onInitListener.onInit(TextToSpeech.SUCCESS)
        return engine.lastSpokenText
    }

    @Test
    fun anAnswerFinishedInTheOpenAppIsReadAloud() {
        answerWith("회의를 정리했어요.")
        val path = File(root, "work/reading-club").apply { mkdirs() }
        val project = call("POST", "/api/projects", """{"name":"reading-club","path":"${path.absolutePath}"}""")
            .let { it["project"]?.jsonObject ?: it }.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"agent","projectId":"$project","title":"모임 준비"}""",
        ).text("sessionId")

        Security.addProvider(SoftwareAndroidKeyStore)
        val context = RuntimeEnvironment.getApplication()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val store = EncryptedHostProfileStore(context, KeystoreTokenCipher(), json)
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken(host.id, token)
        }
        val prefs = DevicePrefs(context)
        prefs.setLastChat(host.id, LastChat(project, sessionId))
        prefs.setReadAloud(true)
        try {
            ActivityScenario.launch(MainActivity::class.java).use {
                await { compose.onAllNodesWithText("모임 준비", substring = true).fetchSemanticsNodes().isNotEmpty() }
                await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
                assertNull(spoken())
                compose.onNodeWithTag("composer-input").performTextInput("정리해 줘")
                compose.onNodeWithTag("composer-primary-action").performClick()
                await { spoken() == "회의를 정리했어요." }
            }
        } finally {
            prefs.setReadAloud(false)
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(host.id, null)
            }
        }
    }
}
