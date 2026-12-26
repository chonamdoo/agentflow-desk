package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.ProviderAccountIsolationStatus
import com.agentflow.mobile.core.model.ProviderLoginAttemptState
import com.agentflow.mobile.core.model.ProviderLoginContract
import com.agentflow.mobile.core.model.ProviderLoginInteraction
import com.agentflow.mobile.core.model.ProviderLoginMobileBoundary
import com.agentflow.mobile.core.model.ProviderLoginVerificationState
import com.agentflow.mobile.core.model.serverErrorMessageKo
import com.agentflow.mobile.core.network.dto.ProviderAccountCapabilitiesDto
import com.agentflow.mobile.core.network.dto.ProviderLoginCommandRequestDto
import com.agentflow.mobile.core.network.dto.ProviderLoginCopyCommandResponseDto
import com.agentflow.mobile.core.network.dto.ProviderLoginSessionResponseDto
import java.io.File
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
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
    fun legacyCopyCommandFixtureRoundtripsWithAndWithoutOptionalFields() {
        val doc = json.parseToJsonElement(fixtureFile("01-legacy-copy-command.json").readText()).jsonObject
        assertEquals(ProviderLoginContract.SCHEMA, doc.getValue("schema").jsonPrimitive.int)
        val cases = doc.getValue("cases").jsonArray
        assertTrue(cases.size >= 2)
        for (element in cases) {
            val obj = element.jsonObject
            val reqJson = obj.getValue("request").jsonObject
            val parsedReq = ProviderLoginCommandRequestDto.parseStrict(reqJson)
            assertTrue(parsedReq is ProviderLoginCommandRequestDto.CopyCommand)
            assertEquals(reqJson, parsedReq.toJsonObject())

            val respJson = obj.getValue("response").jsonObject
            val parsedResp = strictJson.decodeFromString(
                ProviderLoginCopyCommandResponseDto.serializer(),
                respJson.toString(),
            )
            assertEquals(respJson["shellCommand"]?.jsonPrimitive?.content, parsedResp.shellCommand)
            val reencoded = json.parseToJsonElement(
                json.encodeToString(ProviderLoginCopyCommandResponseDto.serializer(), parsedResp),
            ).jsonObject
            assertEquals(respJson["accountId"], reencoded["accountId"])
            assertEquals(respJson["command"], reencoded["command"])
            assertEquals(respJson["profileDir"], reencoded["profileDir"])
        }
    }

    @Test
    fun requestFixtureAcceptsValidActionsAndRejectsInvalidPayloads() {
        val doc = json.parseToJsonElement(fixtureFile("02-login-session-requests.json").readText()).jsonObject
        assertEquals(ProviderLoginContract.SCHEMA, doc.getValue("schema").jsonPrimitive.int)

        for (valid in doc.getValue("valid").jsonArray) {
            val reqJson = valid.jsonObject.getValue("request").jsonObject
            val parsed = ProviderLoginCommandRequestDto.parseStrict(reqJson)
            assertEquals(reqJson, parsed.toJsonObject())
        }

        for (invalid in doc.getValue("invalid").jsonArray) {
            val name = invalid.jsonObject.getValue("name").jsonPrimitive.content
            val reqJson = invalid.jsonObject.getValue("request").jsonObject
            val outcome = runCatching { ProviderLoginCommandRequestDto.parseStrict(reqJson) }
            assertTrue("Expected rejection for $name", outcome.isFailure)
        }
    }

    @Test
    fun sessionStatesFixtureEnforcesTransitionsAuthGenerationAndMobileRedaction() {
        val doc = json.parseToJsonElement(fixtureFile("03-login-session-states.json").readText()).jsonObject
        assertEquals(ProviderLoginContract.SCHEMA, doc.getValue("schema").jsonPrimitive.int)
        assertEquals(ProviderLoginContract.DEFAULT_TTL_SECS, doc.getValue("defaultTtlSecs").jsonPrimitive.long)
        assertEquals(
            ProviderLoginContract.POLL_INTERVAL_MIN_MS,
            doc.getValue("pollIntervalMs").jsonObject.getValue("min").jsonPrimitive.long,
        )
        assertEquals(
            ProviderLoginContract.POLL_INTERVAL_MAX_MS,
            doc.getValue("pollIntervalMs").jsonObject.getValue("max").jsonPrimitive.long,
        )

        var sawDeviceCode = false
        for (item in doc.getValue("states").jsonArray) {
            val respJson = item.jsonObject.getValue("response").jsonObject
            val dto = strictJson.decodeFromString(
                ProviderLoginSessionResponseDto.serializer(),
                respJson.toString(),
            )
            if (dto.deviceUserCode != null) {
                sawDeviceCode = true
                assertNull(dto.redactForMobile().deviceUserCode)
            }
            val domain = dto.toMobileDomain()
            assertTrue("Invalid verification pair for ${domain.attemptId}", domain.hasValidVerificationPair())
        }
        assertTrue(sawDeviceCode)

        val transitions = doc.getValue("transitions").jsonObject
        for (edge in transitions.getValue("allowed").jsonArray) {
            val from = ProviderLoginAttemptState.fromWire(edge.jsonObject.getValue("from").jsonPrimitive.content)
            val to = ProviderLoginAttemptState.fromWire(edge.jsonObject.getValue("to").jsonPrimitive.content)
            assertTrue("$from -> $to should be allowed", from.canTransitionTo(to))
        }
        for (edge in transitions.getValue("rejected").jsonArray) {
            val from = ProviderLoginAttemptState.fromWire(edge.jsonObject.getValue("from").jsonPrimitive.content)
            val to = ProviderLoginAttemptState.fromWire(edge.jsonObject.getValue("to").jsonPrimitive.content)
            assertFalse("$from -> $to should be rejected", from.canTransitionTo(to))
        }

        val fencing = doc.getValue("authGenerationFencing").jsonObject
        val currentGen = fencing.getValue("currentGeneration").jsonPrimitive.long
        val staleDto = strictJson.decodeFromString(
            ProviderLoginSessionResponseDto.serializer(),
            fencing.getValue("attemptResponse").toString(),
        )
        val staleDomain = staleDto.toMobileDomain()
        assertFalse(staleDomain.matchesAuthGeneration(currentGen))
        assertTrue(staleDomain.matchesAuthGeneration(staleDto.authGeneration!!))
        assertFalse(staleDomain.copy(authGeneration = null).matchesAuthGeneration(0L))

        assertFalse(ProviderLoginMobileBoundary.CAN_START_CLI_LOGIN)
        assertFalse(ProviderLoginMobileBoundary.MIRROR_AUTH_URL_OR_CODE)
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
    fun capabilitiesFixtureUnlocksNAccountsStrictlyFromDescriptorAndHandlesUnknownEnums() {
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
            for (account in accounts) {
                val accObj = account.jsonObject
                assertNotEquals(
                    ProviderAccountIsolationStatus.UNKNOWN,
                    ProviderAccountIsolationStatus.fromWire(accObj.getValue("isolationStatus").jsonPrimitive.content),
                )
                assertNotEquals(
                    ProviderLoginVerificationState.UNKNOWN,
                    ProviderLoginVerificationState.fromWire(accObj.getValue("verificationState").jsonPrimitive.content),
                )
            }
        }

        assertEquals(ProviderLoginAttemptState.UNKNOWN, ProviderLoginAttemptState.fromWire("future_state"))
        assertEquals(ProviderLoginInteraction.UNKNOWN, ProviderLoginInteraction.fromWire("future_interaction"))
        assertEquals(ProviderLoginVerificationState.UNKNOWN, ProviderLoginVerificationState.fromWire("future_verification"))
        assertEquals(ProviderAccountIsolationStatus.UNKNOWN, ProviderAccountIsolationStatus.fromWire("future_isolation"))
    }
}
