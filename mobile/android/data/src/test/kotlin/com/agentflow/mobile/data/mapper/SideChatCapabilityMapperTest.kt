package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SideChatCapabilityMapperTest {

    private fun snapshot(schema: Int, state: String) = CapabilitiesSnapshotDto(
        schema = schema,
        items = mapOf(SideChatCapabilityMapper.CAPABILITY to CapabilityEntryDto(state = state)),
    )

    @Test
    fun sideChatOpensOnlyForKnownSchemaWithAvailableState() {
        assertTrue(SideChatCapabilityMapper.isAvailable(snapshot(schema = 1, state = "available")))
        assertFalse(SideChatCapabilityMapper.isAvailable(snapshot(schema = 0, state = "available")))
        assertFalse(SideChatCapabilityMapper.isAvailable(snapshot(schema = 2, state = "available")))
        assertFalse(SideChatCapabilityMapper.isAvailable(snapshot(schema = 1, state = "unavailable")))
        assertFalse(SideChatCapabilityMapper.isAvailable(CapabilitiesSnapshotDto(schema = 1)))
        assertFalse(SideChatCapabilityMapper.isAvailable(null))
    }
}
