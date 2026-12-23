package com.agentflow.mobile.e2e

import androidx.compose.ui.test.onAllNodesWithText
import androidx.test.core.app.ActivityScenario
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.SoftwareAndroidKeyStore
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.storage.EncryptedHostProfileStore
import com.agentflow.mobile.core.network.storage.KeystoreTokenCipher
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import java.io.File
import java.security.Security
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.robolectric.RuntimeEnvironment

abstract class PhoneServerCase : WiringServerCase() {
    protected fun answerWith(text: String) = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "/bin/sleep 2",
            "printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"msg-1\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$text\"}]}}'",
            "printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"$text\",\"session_id\":\"cl-1\"}'",
        ).joinToString("\n", postfix = "\n"),
    )

    protected fun savedItems(sessionId: String, kind: String): List<JsonObject> =
        call("GET", "/api/sessions/$sessionId").getValue("items").jsonArray
            .map { it.jsonObject.getValue("item").jsonObject }.filter { it.text("kind") == kind }

    protected fun newProject(name: String): String {
        val path = File(root, "work/$name").apply { mkdirs() }
        return call("POST", "/api/projects", """{"name":"$name","path":"${path.absolutePath}"}""")
            .let { it["project"]?.jsonObject ?: it }.text("id")
    }

    protected fun newConversation(projectId: String, title: String, role: String = "agent"): String = call(
        "POST",
        "/api/sessions",
        """{"provider":"claude","role":"$role","projectId":"$projectId","title":"$title"}""",
    ).text("sessionId")

    protected fun awaitText(text: String) = await {
        compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    protected fun onPhone(last: LastChat, journey: (HostProfile) -> Unit) = onPhoneApp(last) { _, host -> journey(host) }

    protected fun onPhoneApp(last: LastChat, journey: (ActivityScenario<MainActivity>, HostProfile) -> Unit) {
        Security.addProvider(SoftwareAndroidKeyStore)
        val context = RuntimeEnvironment.getApplication()
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val store = EncryptedHostProfileStore(context, KeystoreTokenCipher(), json)
        runBlocking {
            store.saveProfiles(listOf(host))
            store.saveToken(host.id, token)
        }
        DevicePrefs(context).setLastChat(host.id, last)
        try {
            ActivityScenario.launch(MainActivity::class.java).use { journey(it, host) }
        } finally {
            runBlocking {
                store.saveProfiles(emptyList())
                store.saveToken(host.id, null)
            }
        }
    }
}
