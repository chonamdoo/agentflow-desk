package com.agentflow.mobile.data.repository

import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

class LoginCallbackRelayTest {

    @Test
    fun pastedTextGoesToTheFieldTheServerExpects() {
        val expected = mapOf(
            "http://localhost:1455/callback?code=a" to "callbackUrl",
            "?code=a&state=b" to "query",
            "code=a&state=b" to "query",
            "state=abc&code=xyz" to "query",
            "scope=x&code=xyz" to "query",
            "plain-code" to "code",
        )

        expected.forEach { (pasted, key) ->
            val body = requireNotNull(relayBody(pasted))
            assertEquals(pasted, setOf(key), body.keys)
            assertEquals(pasted, body.getValue(key).jsonPrimitive.content)
        }
    }
}
