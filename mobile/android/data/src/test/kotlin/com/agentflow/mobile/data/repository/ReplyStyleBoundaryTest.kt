package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.ReplyStyleAccount
import com.agentflow.mobile.core.network.api.ReplyStyleIdentity
import com.agentflow.mobile.core.network.api.ReplyStyleResponse
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import kotlinx.serialization.SerializationException
import org.junit.Assert.assertEquals
import kotlinx.serialization.json.Json
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ReplyStyleBoundaryTest {
    @Test
    fun onlyRefusedExampleWritesCanRetainInput() {
        for (saving in listOf(false, true)) {
            for (code in listOf(401, 403)) assertEquals(ReplyStyleResult.Denied, styleFailure(code, saving))
            for (code in listOf(409, 500, 503)) assertEquals(ReplyStyleResult.Retry, styleFailure(code, saving))
        }
        for (code in listOf(400, 422)) {
            assertEquals(ReplyStyleResult.Rejected, styleFailure(code, true))
            assertEquals(ReplyStyleResult.Retry, styleFailure(code, false))
        }
    }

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
