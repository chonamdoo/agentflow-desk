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

        val validUnauth = TailscaleHostValidator.validateEndpoint("http://100.92.14.8:3000")
        assertTrue(validUnauth is HostValidationResult.Valid)
        validUnauth as HostValidationResult.Valid
        assertEquals(TailscaleTransportKind.TAILSCALE_CGNAT_IPV4, validUnauth.transportKind)
        assertEquals("http://100.92.14.8:3000", validUnauth.normalizedBaseUrl)

        val validHttpsAuth = TailscaleHostValidator.validateEndpoint(
            "https://100.92.14.8:3000",
            requiresBearerAuth = true,
        )
        assertTrue(validHttpsAuth is HostValidationResult.Valid)
    }

    @Test
    fun enforcesHttpsForAuthenticatedRemoteHostsAndAllowsLoopback() {
        val cgnatHttpAuth = TailscaleHostValidator.validateEndpoint(
            "http://100.92.14.8:3000",
            requiresBearerAuth = true,
        )
        assertTrue(cgnatHttpAuth is HostValidationResult.Invalid)

        val lanHttpAuth = TailscaleHostValidator.validateEndpoint(
            "http://192.168.1.42:4173",
            requiresBearerAuth = true,
        )
        assertTrue(lanHttpAuth is HostValidationResult.Invalid)

        val lanHttpsAuth = TailscaleHostValidator.validateEndpoint(
            "https://192.168.1.42:4173",
            requiresBearerAuth = true,
        )
        assertTrue(lanHttpsAuth is HostValidationResult.Valid)

        val loopbackAuth = TailscaleHostValidator.validateEndpoint(
            "http://127.0.0.1:4173",
            requiresBearerAuth = true,
        )
        assertTrue(loopbackAuth is HostValidationResult.Valid)

        val emulatorLoopbackAuth = TailscaleHostValidator.validateEndpoint(
            "http://10.0.2.2:4173",
            requiresBearerAuth = true,
        )
        assertTrue(emulatorLoopbackAuth is HostValidationResult.Valid)

        val userInfoRejected = TailscaleHostValidator.validateEndpoint("https://user:pass@desk.tail9f.ts.net")
        assertTrue(userInfoRejected is HostValidationResult.Invalid)

        val queryRejected = TailscaleHostValidator.validateEndpoint("https://desk.tail9f.ts.net?foo=bar")
        assertTrue(queryRejected is HostValidationResult.Invalid)
    }

    @Test
    fun validatesAgUiTemplateStrictly() {
        assertTrue(TailscaleHostValidator.isValidAgUiTemplate("/api/ag-ui/bots/{botId}/stream"))
        assertTrue(TailscaleHostValidator.isValidAgUiTemplate("/api/ag-ui/v2/bots/{botId}/events"))
        assertFalse(TailscaleHostValidator.isValidAgUiTemplate("/api/ag-ui/../admin"))
        assertFalse(TailscaleHostValidator.isValidAgUiTemplate("/api/ag-ui//bots/{botId}/stream"))
        assertFalse(TailscaleHostValidator.isValidAgUiTemplate("https://evil.ts.net/api/ag-ui/bots/{botId}/stream"))
        assertFalse(TailscaleHostValidator.isValidAgUiTemplate("/api/other/bots/{botId}/stream"))
        assertFalse(TailscaleHostValidator.isValidAgUiTemplate("/api/ag-ui/bots/{botId}/stream?x=1"))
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
    fun parsesAgentFlowPairDeepLinkWithTailscaleAndHttpsLanFallback() {
        val uri = "agentflow://pair?host=https%3A%2F%2Fdesk.tail9f.ts.net&tailscaleHost=https%3A%2F%2Fdesk.tail9f.ts.net&lanHost=https%3A%2F%2F192.168.0.15%3A3000&token=tok_live_123&version=0.7.10&agUiTemplate=%2Fapi%2Fag-ui%2Fbots%2F%7BbotId%7D%2Fstream"
        val result = PairingUriParser.parse(uri)
        assertTrue(result is PairingParseResult.Success)
        val payload = (result as PairingParseResult.Success).payload
        assertEquals("https://desk.tail9f.ts.net", payload.primaryBaseUrl)
        assertEquals("https://desk.tail9f.ts.net", payload.tailscaleHost)
        assertEquals("https://192.168.0.15:3000", payload.lanHost)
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
    fun rejectsPlaintextAuthenticatedPairingAndMalformedAgUiTemplate() {
        val plaintextCgnat = """{"tailscaleHost":"http://100.80.12.3:3000","token":"bearer_abc"}"""
        assertTrue(PairingUriParser.parse(plaintextCgnat) is PairingParseResult.Failure)

        val plaintextLan = "agentflow://pair?host=http%3A%2F%2F192.168.1.20%3A4317&token=cds_secret"
        assertTrue(PairingUriParser.parse(plaintextLan) is PairingParseResult.Failure)

        val badTemplate = "agentflow://pair?host=https%3A%2F%2Fdesk.tail9f.ts.net&token=cds_ok&agUiTemplate=%2Fapi%2Fag-ui%2F..%2Fsecrets"
        assertTrue(PairingUriParser.parse(badTemplate) is PairingParseResult.Failure)

        val httpsCgnat = """{"tailscaleHost":"https://100.80.12.3:3000","lanHost":"https://10.0.0.5:3000","token":"bearer_abc"}"""
        val ok = PairingUriParser.parse(httpsCgnat)
        assertTrue(ok is PairingParseResult.Success)
        val payload = (ok as PairingParseResult.Success).payload
        assertEquals(TailscaleTransportKind.TAILSCALE_CGNAT_IPV4, payload.transportKind)
        assertNull(payload.environmentId)

        val missingToken = PairingUriParser.parse("agentflow://pair?host=https://desk.tail9f.ts.net")
        assertTrue(missingToken is PairingParseResult.Failure)
    }

    @Test
    fun validatesBracketedAndBareIpv6LoopbackWithAndWithoutPort() {
        val bracketedWithPort = TailscaleHostValidator.validateEndpoint(
            "[::1]:4317",
            requiresBearerAuth = true,
        )
        assertTrue(bracketedWithPort is HostValidationResult.Valid)
        bracketedWithPort as HostValidationResult.Valid
        assertEquals("http://[::1]:4317", bracketedWithPort.normalizedBaseUrl)
        assertEquals("[::1]", bracketedWithPort.host)
        assertEquals(4317, bracketedWithPort.port)
        assertEquals(TailscaleTransportKind.LAN_FALLBACK, bracketedWithPort.transportKind)

        val bracketedNoPort = TailscaleHostValidator.validateEndpoint(
            "[::1]",
            requiresBearerAuth = true,
        )
        assertTrue(bracketedNoPort is HostValidationResult.Valid)
        bracketedNoPort as HostValidationResult.Valid
        assertEquals("http://[::1]", bracketedNoPort.normalizedBaseUrl)
        assertEquals(80, bracketedNoPort.port)

        val bareIpv6 = TailscaleHostValidator.validateEndpoint(
            "::1",
            requiresBearerAuth = true,
        )
        assertTrue(bareIpv6 is HostValidationResult.Valid)
        bareIpv6 as HostValidationResult.Valid
        assertEquals("http://[::1]", bareIpv6.normalizedBaseUrl)
        assertEquals(80, bareIpv6.port)

        val explicitHttpIpv6 = TailscaleHostValidator.validateEndpoint(
            "http://[::1]:4317",
            requiresBearerAuth = true,
        )
        assertTrue(explicitHttpIpv6 is HostValidationResult.Valid)
        explicitHttpIpv6 as HostValidationResult.Valid
        assertEquals("http://[::1]:4317", explicitHttpIpv6.normalizedBaseUrl)
        assertEquals(4317, explicitHttpIpv6.port)
    }

    @Test
    fun preservesValidHttpLanFallbackAlongsideHttpsTailscaleHostAndDropsPublicLanHost() {
        val uriWithHttpLan = "agentflow://pair?tailscaleHost=https%3A%2F%2Fdesk.tail9f.ts.net&lanHost=http%3A%2F%2F192.168.1.42%3A4317&token=tok_live_123"
        val parsed = PairingUriParser.parse(uriWithHttpLan)
        assertTrue(parsed is PairingParseResult.Success)
        val payload = (parsed as PairingParseResult.Success).payload
        assertEquals("https://desk.tail9f.ts.net", payload.primaryBaseUrl)
        assertEquals("https://desk.tail9f.ts.net", payload.tailscaleHost)
        assertEquals("http://192.168.1.42:4317", payload.lanHost)

        val uriWithPublicLan = "agentflow://pair?tailscaleHost=https%3A%2F%2Fdesk.tail9f.ts.net&lanHost=http%3A%2F%2Fevil.example.com%3A4317&token=tok_live_123"
        val parsedPublicLan = PairingUriParser.parse(uriWithPublicLan)
        assertTrue(parsedPublicLan is PairingParseResult.Success)
        val publicLanPayload = (parsedPublicLan as PairingParseResult.Success).payload
        assertEquals("https://desk.tail9f.ts.net", publicLanPayload.primaryBaseUrl)
        assertNull(publicLanPayload.lanHost)
    }
}
