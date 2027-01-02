package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CapabilityAvailability
import com.agentflow.mobile.core.model.CapabilityDecision
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PlanApprovalGuard
import com.agentflow.mobile.core.model.ProviderDiscoveryFormatter
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.UpdateAccessPolicy
import com.agentflow.mobile.core.model.UpdateRemoteBlockReason
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginCallbackRelayTest {

    @Test
    fun pastedTextGoesToTheFieldTheServerExpects() {
        val expected = mapOf(
            "http://localhost:1455/callback?code=a" to ("callbackUrl" to "http://localhost:1455/callback?code=a"),
            "http://127.0.0.1:1455/callback?code=a" to ("callbackUrl" to "http://127.0.0.1:1455/callback?code=a"),
            "localhost:1455/callback?code=a" to ("callbackUrl" to "http://localhost:1455/callback?code=a"),
            "?code=a&state=b" to ("query" to "?code=a&state=b"),
            "code=a&state=b" to ("query" to "code=a&state=b"),
            "state=abc&code=xyz" to ("query" to "state=abc&code=xyz"),
            "scope=x&code=xyz" to ("query" to "scope=x&code=xyz"),
            "plain-code" to ("code" to "plain-code"),
        )

        expected.forEach { (pasted, expectedPair) ->
            val (key, expectedValue) = expectedPair
            val body = requireNotNull(relayBody(pasted))
            assertEquals(pasted, setOf(key), body.keys)
            assertEquals(pasted, expectedValue, body.getValue(key).jsonPrimitive.content)
        }

        val rejected = listOf(
            "https://localhost:1455/callback?code=a",
            "http://evil.example:1455/callback?code=a",
            "http://[::1]:1455/callback?code=a",
            "http://user:pass@localhost:1455/callback?code=a",
            "http://localhost/callback?code=a",
            "http://localhost:1455/callback?code=a#frag",
            "http://localhost:1455/callback\r\nX-Injected: 1",
            "plain-code\u0000injected",
            "a".repeat(LoginCallbackRelayPolicy.MAX_INPUT_BYTES + 1),
        )
        rejected.forEach { raw ->
            assertNull("expected null relayBody for $raw", relayBody(raw))
            assertTrue("expected invalid parseRelayBody for $raw", parseRelayBody(raw) is RelayBodyParseResult.Invalid)
        }

        assertTrue(LoginCallbackRelayPolicy.isDisabledInEnv("1", null))
        assertTrue(LoginCallbackRelayPolicy.isDisabledInEnv(null, "1"))
        assertFalse(LoginCallbackRelayPolicy.isDisabledInEnv("0", "0"))
        assertTrue(LoginCallbackRelayPolicy.UNSHIP_TRIGGER.isNotBlank())

        assertEquals(HostMode.NORMAL, HostMode.fromWire("normal"))
        assertEquals(HostMode.BOOT_HOLD, HostMode.fromWire("boot-hold"))
        assertEquals(HostMode.QUARANTINE, HostMode.fromWire("quarantine"))
        assertEquals(HostMode.ADOPTING, HostMode.fromWire("adopting"))
        assertEquals(HostMode.UNKNOWN, HostMode.fromWire(null))
        assertEquals(HostMode.UNKNOWN, HostMode.fromWire(""))
        assertEquals(HostMode.UNKNOWN, HostMode.fromWire("future_lockdown_mode"))
        assertTrue(HostMode.UNKNOWN.isRestricted)
        assertFalse(HostMode.NORMAL.isRestricted)
        assertEquals(
            UpdateRemoteBlockReason.CONFLICT_409,
            UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                scope = MobileScope.MOBILE_STANDARD.wire,
                capability = CapabilityDecision(availability = CapabilityAvailability.AVAILABLE),
                hostMode = "future_lockdown_mode",
                estopActive = false,
            ),
        )
        assertEquals(
            UpdateRemoteBlockReason.CONFLICT_409,
            UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                scope = MobileScope.MOBILE_STANDARD.wire,
                capability = CapabilityDecision(availability = CapabilityAvailability.AVAILABLE),
                hostMode = null,
                estopActive = false,
            ),
        )
        assertEquals(
            UpdateRemoteBlockReason.CONFLICT_409,
            UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                scope = MobileScope.MOBILE_STANDARD.wire,
                capability = CapabilityDecision(availability = CapabilityAvailability.AVAILABLE),
                hostMode = "   ",
                estopActive = false,
            ),
        )
        assertNull(
            UpdateAccessPolicy.resolveServerRemoteInstallBlock(
                scope = MobileScope.MOBILE_STANDARD.wire,
                capability = CapabilityDecision(availability = CapabilityAvailability.AVAILABLE),
                hostMode = "normal",
                estopActive = false,
            ),
        )

        assertTrue(PlanApprovalGuard.hasNonEmptyPlanText("수정"))
        assertTrue(PlanApprovalGuard.hasNonEmptyPlanText("[수정]"))
        assertTrue(PlanApprovalGuard.hasNonEmptyPlanText("deploy"))
        assertFalse(PlanApprovalGuard.hasNonEmptyPlanText("{}"))
        assertFalse(PlanApprovalGuard.hasNonEmptyPlanText("null"))
        assertFalse(PlanApprovalGuard.hasNonEmptyPlanText("true"))
        assertFalse(PlanApprovalGuard.hasNonEmptyPlanText("123"))
        assertFalse(
            PlanApprovalGuard.isEmptyPlanApprovalBlocked(
                toolName = "ExitPlanMode",
                toolInput = Json.parseToJsonElement("""{"plan":"수정"}"""),
            ),
        )
        assertTrue(
            PlanApprovalGuard.isEmptyPlanApprovalBlocked(
                toolName = "ExitPlanMode",
                toolInput = Json.parseToJsonElement("{}"),
            ),
        )

        val staleCache = ProviderDiscoveryInfo(
            status = "failed",
            failureKind = "auth_required",
            fetchedAt = "2027-01-02T00:00:00Z",
        )
        val freshSnapshot = ProviderDiscoveryInfo(
            status = "live",
            omittedModelCount = 1,
            fetchedAt = "2027-01-02T01:00:00Z",
        )
        val untimestampedCache = ProviderDiscoveryInfo(
            status = "failed",
            failureKind = "unavailable",
        )
        val newerRefresh = ProviderDiscoveryInfo(
            status = "live",
            omittedModelCount = 2,
            fetchedAt = "2027-01-02T02:00:00Z",
        )
        assertEquals(freshSnapshot, ProviderDiscoveryFormatter.selectFresher(staleCache, freshSnapshot))
        assertEquals(freshSnapshot, ProviderDiscoveryFormatter.selectFresher(untimestampedCache, freshSnapshot))
        assertEquals(newerRefresh, ProviderDiscoveryFormatter.selectFresher(newerRefresh, freshSnapshot))
    }
}
