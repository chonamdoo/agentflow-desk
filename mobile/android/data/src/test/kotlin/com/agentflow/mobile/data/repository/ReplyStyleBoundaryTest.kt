package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReplyStyleResponse
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ReplyStyleBoundaryTest {
    @Test
    fun contextRequiresVerifiedAccountAndDevice() {
        val id = Json.decodeFromString<ReplyStyleIdentity>("""{"accountId":"user:1","deviceId":"android.2"}""")
        assertTrue(id.valid)
        assertThrows(SerializationException::class.java) {
            Json.decodeFromString<ReplyStyleIdentity>("""{"accountId":"user:1"}""")
        }
        assertFalse(id.copy(deviceId = "").valid)
        assertFalse(id.copy(accountId = "a/b").valid)
        val own = ReplyStyleResponse("user:1", true, listOf(ReplyStyleAccount("user:1")))
        assertTrue(own.matches(id))
        assertFalse(own.copy(styleActive = false).matches(id))
        assertFalse(own.copy(examples = List(11) { ReplyStyleAccount(id.accountId) }).matches(id))
        assertFalse(own.copy(examples = listOf(ReplyStyleAccount("user:2"))).matches(id))
    }
}
