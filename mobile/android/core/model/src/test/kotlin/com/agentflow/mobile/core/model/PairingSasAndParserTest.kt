package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingSasAndParserTest {

    private val goldenCode = "afp_test_0123456789abcdef"
    private val goldenHost = "https://macbookpro.tail64535c.ts.net"

    @Test
    fun goldenVectorMatchesTheCrossPlatformFormula() {
        assertEquals("9ED \u2014 CA4", PairingSas.verificationCode(goldenCode, goldenHost, "env-test-1", "mobile:standard"))
    }

    @Test
    fun hostIsNormalizedBeforeHashing() {
        val expected = "9ED \u2014 CA4"
        listOf(
            "https://macbookpro.tail64535c.ts.net/",
            "https://MacBookPro.Tail64535c.TS.net",
            "https://macbookpro.tail64535c.ts.net:443",
            "HTTPS://macbookpro.tail64535c.ts.net:443/",
            "  https://macbookpro.tail64535c.ts.net  ",
        ).forEach { host ->
            assertEquals(host, expected, PairingSas.verificationCode(goldenCode, host, "env-test-1", "mobile:standard"))
        }
        assertEquals("http://100.64.0.7", PairingSas.normalizeHost("http://100.64.0.7:80/"))
        assertEquals("https://desk.tail1.ts.net:8443", PairingSas.normalizeHost("https://desk.tail1.ts.net:8443/"))
        assertEquals("http://[::1]:4317", PairingSas.normalizeHost("http://[::1]:4317/"))
        assertEquals("https://macbookpro.tail64535c.ts.net.", PairingSas.normalizeHost("https://macbookpro.tail64535c.ts.net./"))
        assertEquals(
            "6CE \u2014 283",
            PairingSas.verificationCode(goldenCode, "https://macbookpro.tail64535c.ts.net.", "env-test-1", "mobile:standard"),
        )
    }

    @Test
    fun codeEnvAndScopeAreTrimmedAndNormalized() {
        assertEquals("9ED \u2014 CA4", PairingSas.verificationCode("  $goldenCode ", goldenHost, " env-test-1 ", "mobile:standard"))
        assertEquals("9ED \u2014 CA4", PairingSas.verificationCode(goldenCode, goldenHost, "env-test-1", null))
        assertEquals("9ED \u2014 CA4", PairingSas.verificationCode(goldenCode, goldenHost, "env-test-1", "mobile:admin"))
        assertEquals("7F2 \u2014 03A", PairingSas.verificationCode(goldenCode, goldenHost, null, "mobile:standard"))
        assertEquals("7C3 \u2014 509", PairingSas.verificationCode(goldenCode, "$goldenHost:8443", "env-test-1", "mobile:readonly"))
        assertNull(PairingSas.verificationCode("  ", goldenHost, "env-test-1", "mobile:standard"))
        assertNull(PairingSas.verificationCode(goldenCode, "not a url", "env-test-1", "mobile:standard"))
    }

    @Test
    fun agentflowPairUriCarriesExpiresAtEpochMs() {
        val parsed = PairingUriParser.parse(
            "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=$goldenCode&env=env-test-1&version=0.1.0&expiresAt=1764500000000",
        ) as PairingParseResult.Success
        assertEquals(1_764_500_000_000L, parsed.payload.expiresAtEpochMs)
        assertEquals("https://macbookpro.tail64535c.ts.net", parsed.payload.primaryBaseUrl)
        assertEquals("mobile:standard", parsed.payload.scope)
        assertTrue(parsed.payload.isExchangeCode)
        assertFalse(parsed.payload.isExpiredAt(1_764_499_999_999L))
        assertTrue(parsed.payload.isExpiredAt(1_764_500_000_000L))
    }

    @Test
    fun parsedTrailingDotQrPreservesSasHostParityWithRustAndIos() {
        val parsed = PairingUriParser.parse(
            "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net.&code=$goldenCode&env=env-test-1&scope=mobile:standard",
        ) as PairingParseResult.Success
        assertEquals("https://macbookpro.tail64535c.ts.net", parsed.payload.primaryBaseUrl)
        assertEquals("https://macbookpro.tail64535c.ts.net.", parsed.payload.sasHost)
        assertEquals(
            "6CE \u2014 283",
            PairingSas.verificationCode(
                parsed.payload.pairingCodeOrToken,
                parsed.payload.sasHost ?: parsed.payload.primaryBaseUrl,
                parsed.payload.environmentId,
                parsed.payload.scope,
            ),
        )
    }

    @Test
    fun legacyAfdeskPairUriHasNoExpiryAndKeepsItsScope() {
        val parsed = PairingUriParser.parse(
            "afdesk-pair://v1?url=https://macbookpro.tail64535c.ts.net&code=$goldenCode&env=env-test-1&scope=mobile:readonly",
        ) as PairingParseResult.Success
        assertNull(parsed.payload.expiresAtEpochMs)
        assertFalse(parsed.payload.isExpiredAt(Long.MAX_VALUE))
        assertEquals("mobile:readonly", parsed.payload.scope)
        assertEquals("읽기 전용", PrimaryUiLabels.pairingPermissionKo(parsed.payload.scope))
        assertEquals("표준 접근 · 조회·승인", PrimaryUiLabels.pairingPermissionKo("mobile:standard"))
    }

    @Test
    fun expiresAtAcceptsIsoAndRejectsGarbage() {
        assertEquals(1_764_500_000_000L, PairingUriParser.parseExpiresAt("2025-11-30T10:53:20Z"))
        assertNull(PairingUriParser.parseExpiresAt("soon"))
        assertNull(PairingUriParser.parseExpiresAt("0"))
        assertNull(PairingUriParser.parseExpiresAt(""))
    }

    @Test
    fun hostSelectionPrefersTailscaleThenUrlThenHostThenLan() {
        fun primary(query: String) =
            (PairingUriParser.parse("agentflow://pair?code=$goldenCode&$query") as PairingParseResult.Success).payload.primaryBaseUrl

        assertEquals(
            "https://ts.tail1.ts.net",
            primary("tailscaleHost=https://ts.tail1.ts.net&url=https://url.tail1.ts.net&host=https://host.tail1.ts.net&lanHost=https://192.168.0.2"),
        )
        assertEquals(
            "https://url.tail1.ts.net",
            primary("url=https://url.tail1.ts.net&host=https://host.tail1.ts.net&lanHost=https://192.168.0.2"),
        )
        assertEquals("https://host.tail1.ts.net", primary("host=https://host.tail1.ts.net&lanHost=https://192.168.0.2"))
        assertEquals("https://192.168.0.2", primary("lanHost=https://192.168.0.2"))
    }
}
