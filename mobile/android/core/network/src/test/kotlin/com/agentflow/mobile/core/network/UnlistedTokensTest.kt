package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.storage.withoutUnlistedTokens
import kotlinx.serialization.builtins.ListSerializer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class UnlistedTokensTest {
    private val json = NetworkModule.provideJson()

    private fun saved(vararg ids: String) = json.encodeToString(
        ListSerializer(HostProfile.serializer()),
        ids.map {
            HostProfile(
                id = it,
                displayName = it,
                baseUrl = "https://$it.example.test",
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            )
        },
    )

    @Test
    fun aTokenWhoseComputerIsNotListedIsRemovedAndTheRestStay() {
        assertEquals("""{"kept":"a"}""", json.withoutUnlistedTokens(saved("kept", "unpaired"), """{"kept":"a","removed":"b"}"""))
        assertEquals("{}", json.withoutUnlistedTokens(null, """{"removed":"b"}"""))
        assertEquals("{}", json.withoutUnlistedTokens(saved(), """{"removed":"b"}"""))
    }

    @Test
    fun nothingIsWrittenWhenEveryTokenIsListed() {
        assertNull(json.withoutUnlistedTokens(saved("kept"), """{"kept":"a"}"""))
        assertNull(json.withoutUnlistedTokens(saved("kept"), null))
    }

    @Test
    fun anUnreadableListOrTokenMapDeletesNothing() {
        assertNull(json.withoutUnlistedTokens("not a list", """{"kept":"a"}"""))
        assertNull(json.withoutUnlistedTokens(saved("kept"), "not a map"))
    }
}
