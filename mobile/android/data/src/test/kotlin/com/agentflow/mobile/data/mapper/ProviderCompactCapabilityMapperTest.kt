package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.dto.ProviderDescriptorDto
import com.agentflow.mobile.core.network.dto.RunnerCapabilitiesDto
import com.agentflow.mobile.core.network.dto.RunnerProviderDto
import com.agentflow.mobile.core.network.dto.SnapshotRunnerDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Test

class ProviderCompactCapabilityMapperTest {

    @Test
    fun compactSupportComesFromTheRunnerListAndStaysUnknownWithoutIt() {
        val directory = mapProviderDirectory(
            descriptors = listOf(ProviderDescriptorDto(id = "yes"), ProviderDescriptorDto(id = "no"), ProviderDescriptorDto(id = "absent")),
            runners = listOf(
                RunnerProviderDto("yes", RunnerCapabilitiesDto(compact = true)),
                RunnerProviderDto("no", RunnerCapabilitiesDto(compact = false)),
            ),
        )

        assertEquals(listOf(true, false, null), directory.entries.map { it.supportsCompact })
    }

    @Test
    fun aRunnerWithoutCapabilitiesStaysUnknown() {
        val runners = Json.decodeFromString<SnapshotRunnerDto>(
            """{"providers":[{"id":"bare"},{"id":"empty","capabilities":{}}]}""",
        ).providers
        val directory = mapProviderDirectory(
            descriptors = listOf(ProviderDescriptorDto(id = "bare"), ProviderDescriptorDto(id = "empty")),
            runners = runners,
        )

        assertEquals(listOf(null, null), directory.entries.map { it.supportsCompact })
    }
}
