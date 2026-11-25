package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TailscaleAndPairingTest {

    @Test
    fun validatesMagicDnsHostWithHttps() {
        assertTrue(TailscaleHostValidator.isMagicDnsHost("mac-studio.tail1a2b3.ts.net"))
        val valid = TailscaleHostValidator.validateEndpoint("mac-studio.tail1a2b3.ts.net")
        assertTrue(valid is HostValidationResult.Valid)
        valid as HostValidationResult.Valid
        assertEquals("https://mac-studio.tail1a2b3.ts.net", valid.normalizedBaseUrl)
        assertEquals(TailscaleTransportKind.TAILSCALE_MAGIC_DNS, valid.transportKind)

        val plainHttp = TailscaleHostValidator.validateEndpoint("http://mac-studio.tail1a2b3.ts.net")
        assertTrue(plainHttp is HostValidationResult.Invalid)
    }

    @Test
    fun validatesTailscaleCgnatIpv4RangeBoundaries() {
        assertTrue(TailscaleHostValidator.isTailscaleCgnatIpv4("100.64.0.1"))
        assertTrue(TailscaleHostValidator.isTailscaleCgnatIpv4("100.101.42.9"))
        assertTrue(TailscaleHostValidator.isTailscaleCgnatIpv4("100.127.255.254"))
        assertFalse(TailscaleHostValidator.isTailscaleCgnatIpv4("100.63.255.255"))
        assertFalse(TailscaleHostValidator.isTailscaleCgnatIpv4("100.128.0.1"))
        assertFalse(TailscaleHostValidator.isTailscaleCgnatIpv4("8.8.8.8"))

        val valid = TailscaleHostValidator.validateEndpoint("http://100.92.14.8:3000")
        assertTrue(valid is HostValidationResult.Valid)
        valid as HostValidationResult.Valid
        assertEquals(TailscaleTransportKind.TAILSCALE_CGNAT_IPV4, valid.transportKind)
        assertEquals("http://100.92.14.8:3000", valid.normalizedBaseUrl)
    }

    @Test
    fun acceptsLanFallbackAndRejectsPublicHosts() {
        val lan = TailscaleHostValidator.validateEndpoint("http://192.168.1.42:4173")
        assertTrue(lan is HostValidationResult.Valid)
        assertEquals(
            TailscaleTransportKind.LAN_FALLBACK,
            (lan as HostValidationResult.Valid).transportKind,
        )

        val publicHost = TailscaleHostValidator.validateEndpoint("https://example.com")
        assertTrue(publicHost is HostValidationResult.Invalid)
    }

    @Test
    fun parsesAgentFlowPairDeepLinkWithTailscaleAndLanFallback() {
        val uri = "agentflow://pair?host=https%3A%2F%2Fdesk.tail9f.ts.net&tailscaleHost=https%3A%2F%2Fdesk.tail9f.ts.net&lanHost=http%3A%2F%2F192.168.0.15%3A3000&token=tok_live_123&version=0.7.10&agUiTemplate=%2Fapi%2Fag-ui%2Fbots%2F%7BbotId%7D%2Fstream"
        val result = PairingUriParser.parse(uri)
        assertTrue(result is PairingParseResult.Success)
        val payload = (result as PairingParseResult.Success).payload
        assertEquals("https://desk.tail9f.ts.net", payload.primaryBaseUrl)
        assertEquals("https://desk.tail9f.ts.net", payload.tailscaleHost)
        assertEquals("http://192.168.0.15:3000", payload.lanHost)
        assertEquals("tok_live_123", payload.pairingCodeOrToken)
        assertEquals("0.7.10", payload.serverVersion)
        assertEquals(TailscaleTransportKind.TAILSCALE_MAGIC_DNS, payload.transportKind)
        assertFalse(payload.isExchangeCode)
    }

    @Test
    fun parsesLegacyAfdeskPairUriWithExchangeCode() {
        val uri = "afdesk-pair://v1?url=https%3A%2F%2Fstudio.tail9f.ts.net&code=afp_secretCode&env=host-01&scope=mobile%3Astandard"
        val result = PairingUriParser.parse(uri)
        assertTrue(result is PairingParseResult.Success)
        val payload = (result as PairingParseResult.Success).payload
        assertEquals("https://studio.tail9f.ts.net", payload.primaryBaseUrl)
        assertEquals("afp_secretCode", payload.pairingCodeOrToken)
        assertEquals("host-01", payload.environmentId)
        assertEquals("mobile:standard", payload.scope)
        assertTrue(payload.isExchangeCode)
    }

    @Test
    fun parsesQrJsonPayloadAndRejectsMissingToken() {
        val json = """{"tailscaleHost":"http://100.80.12.3:3000","lanHost":"http://10.0.0.5:3000","token":"bearer_abc"}"""
        val ok = PairingUriParser.parse(json)
        assertTrue(ok is PairingParseResult.Success)
        val payload = (ok as PairingParseResult.Success).payload
        assertEquals(TailscaleTransportKind.TAILSCALE_CGNAT_IPV4, payload.transportKind)
        assertNull(payload.environmentId)

        val missingToken = PairingUriParser.parse("agentflow://pair?host=https://desk.tail9f.ts.net")
        assertTrue(missingToken is PairingParseResult.Failure)
    }
}
