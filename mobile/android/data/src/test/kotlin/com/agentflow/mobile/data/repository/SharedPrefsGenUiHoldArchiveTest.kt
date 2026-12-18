package com.agentflow.mobile.data.repository

import android.content.SharedPreferences
import com.agentflow.mobile.core.model.HostSessionKey
import com.agentflow.mobile.domain.usecase.GenUiHoldRecord
import com.agentflow.mobile.domain.usecase.GenUiThread
import java.lang.reflect.Proxy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SharedPrefsGenUiHoldArchiveTest {
    private val stored = mutableMapOf<String, String>()
    private val editor: SharedPreferences.Editor = proxy { method, args ->
        when (method) {
            "putString" -> stored[args[0] as String] = args[1] as String
            "remove" -> stored.remove(args[0] as String)
            "apply" -> return@proxy null
            else -> error(method)
        }
        editorSelf()
    }
    private val prefs: SharedPreferences = proxy { method, args ->
        when (method) {
            "getString" -> stored[args[0] as String] ?: args[1]
            "edit" -> editor
            else -> error(method)
        }
    }

    private fun editorSelf(): Any = editor

    private inline fun <reified T : Any> proxy(crossinline answer: (String, Array<out Any?>) -> Any?): T =
        Proxy.newProxyInstance(T::class.java.classLoader, arrayOf(T::class.java)) { _, method, args ->
            answer(method.name, args ?: emptyArray())
        } as T

    private fun thread(hostId: String = "host-1", baseUrl: String = "https://desk.tail9f.ts.net", pairedAt: Long = 1L, botId: String = "bot-a") =
        GenUiThread(HostSessionKey(hostId, baseUrl, pairedAt), botId)

    @Test
    fun aRecordIsReadBackOnlyForTheSameHostSessionAndBot() {
        val record = GenUiHoldRecord(isThreadHeld = true, heldBlockIds = setOf("x", "a/b:1"), submittedBlockIds = setOf("y"))
        SharedPrefsGenUiHoldArchive(prefs).save(thread(), record)

        val restarted = SharedPrefsGenUiHoldArchive(prefs)
        assertEquals(record, restarted.load(thread()))
        val others = listOf(
            thread(hostId = "host-2"),
            thread(baseUrl = "https://second.tail9f.ts.net"),
            thread(pairedAt = 2L),
            thread(botId = "bot-b"),
            GenUiThread(null, "bot-a"),
        )
        for (other in others) assertNull("$other", restarted.load(other))

        restarted.save(thread(), null)
        assertTrue(stored.isEmpty())
    }

    @Test
    fun anUnreadableRecordLocksOnlyItsOwnThread() {
        val archive = SharedPrefsGenUiHoldArchive(prefs)
        archive.save(thread(), GenUiHoldRecord(heldBlockIds = setOf("x")))
        val key = stored.keys.single()
        for (damaged in listOf("", "{", "{}", "[]", """{"isThreadHeld":false}""")) {
            stored[key] = damaged
            assertEquals(damaged, GenUiHoldRecord(isThreadHeld = true), archive.load(thread()))
            assertNull(archive.load(thread(botId = "bot-b")))
        }
    }
}
