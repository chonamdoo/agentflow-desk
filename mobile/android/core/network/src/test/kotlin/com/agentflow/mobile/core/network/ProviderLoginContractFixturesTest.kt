package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.ProviderLoginContract
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.dto.ProviderAccountCapabilitiesDto
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProviderLoginContractFixturesTest {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = false
    }

    private val strictJson = Json {
        ignoreUnknownKeys = false
        encodeDefaults = false
    }

    private fun fixtureFile(name: String): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".")
        while (dir != null) {
            val candidate = File(dir, "design/fixtures/provider-login/v1/$name")
            if (candidate.exists()) return candidate
            dir = dir.parentFile
        }
        error("Could not locate design/fixtures/provider-login/v1/$name")
    }

    @Test
    fun accessControlFixtureMapsMobileForbiddenAndAllThreePermanent409Codes() {
        val doc = json.parseToJsonElement(fixtureFile("04-access-control-errors.json").readText()).jsonObject
        assertEquals(ProviderLoginContract.SCHEMA, doc.getValue("schema").jsonPrimitive.int)

        val callers = doc.getValue("callerMatrix").jsonArray
        assertEquals(5, callers.size)
        for (caller in callers) {
            val obj = caller.jsonObject
            val id = obj.getValue("caller").jsonPrimitive.content
            assertFalse("mirrorAuthUrlOrCode must be false for $id", obj.getValue("mirrorAuthUrlOrCode").jsonPrimitive.boolean)
            if (id == "mobile_standard" || id == "mobile_readonly" || id == "remote_browser") {
                assertEquals("403 forbidden", obj.getValue("loginStart").jsonPrimitive.content)
                assertEquals("403 forbidden", obj.getValue("loginStatus").jsonPrimitive.content)
                assertEquals("403 forbidden", obj.getValue("loginCancel").jsonPrimitive.content)
            }
        }

        val forbidden = doc.getValue("mobileLoginForbiddenResponse").jsonObject
        assertEquals(403, forbidden.getValue("status").jsonPrimitive.int)
        assertEquals(
            ProviderLoginContract.ERROR_LOGIN_FORBIDDEN,
            forbidden.getValue("body").jsonObject.getValue("error").jsonObject.getValue("code").jsonPrimitive.content,
        )

        val errorCodes = doc.getValue("accountErrorCodes").jsonArray
        val permanentCodes = setOf(
            ProviderLoginContract.ERROR_AUTO_SWITCH_FORBIDDEN,
            ProviderLoginContract.ERROR_RETRY_TRANSFER_FORBIDDEN,
            ProviderLoginContract.ERROR_NEW_SESSION_REQUIRED,
        )
        for (code in permanentCodes) {
            val found = errorCodes.firstOrNull { it.jsonObject.getValue("code").jsonPrimitive.content == code }
            assertNotNull("Missing error code $code", found)
            assertEquals(409, found!!.jsonObject.getValue("status").jsonPrimitive.int)
            val ko = serverErrorMessageKo(code, "raw english error")
            assertNotNull("Missing Korean message for $code", ko)
            assertFalse("Korean message must not echo raw code for $code", ko!!.contains(code))
        }

        for (entry in errorCodes) {
            val code = entry.jsonObject.getValue("code").jsonPrimitive.content
            val ko = serverErrorMessageKo(code, "raw error")
            assertNotNull("Missing Korean message for $code", ko)
            assertFalse("Fallback leaked raw code for $code: $ko", ko!!.startsWith("처리하지 못했습니다"))
        }
    }

    @Test
    fun capabilitiesFixtureUnlocksNAccountsStrictlyFromDescriptor() {
        val doc = json.parseToJsonElement(fixtureFile("05-capabilities-n-account.json").readText()).jsonObject
        assertEquals(ProviderLoginContract.SCHEMA, doc.getValue("schema").jsonPrimitive.int)

        val profiles = doc.getValue("profiles").jsonArray
        assertTrue(profiles.any { it.jsonObject.getValue("providerId").jsonPrimitive.content == "provider-next" })

        for (profile in profiles) {
            val obj = profile.jsonObject
            val capsDto = strictJson.decodeFromString(
                ProviderAccountCapabilitiesDto.serializer(),
                obj.getValue("capabilities").toString(),
            )
            val caps = capsDto.toDomain()
            val expectedMulti = obj.getValue("expectedMultiAccountUnlocked").jsonPrimitive.boolean
            assertEquals(expectedMulti, caps.supportsMultiAccount)
            assertEquals(expectedMulti && caps.concurrentMultiAccount, caps.supportsConcurrentMultiAccount)
            assertEquals(caps.isolatedMultiProfile && caps.individualLogout, caps.supportsIndividualLogout)

            val accounts = obj.getValue("sampleAccounts").jsonArray
            if (expectedMulti) {
                assertTrue(accounts.size >= 3)
            } else {
                assertTrue(accounts.size <= 1)
            }
        }
    }
}
