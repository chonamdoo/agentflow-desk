package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.dto.HostResourcesRealtimeParser
import com.agentflow.mobile.core.network.dto.HostStatusDto
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HostResourcesParserTest {
    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    @Test
    fun hostStatusDtoDistinguishesOmittedNullEmptyAndPopulatedServers() {
        val omitted = json.decodeFromString<HostStatusDto>("""{"mode":"normal"}""")
        assertNull(omitted.hostResources)
        assertNull(omitted.servers)

        val explicitNull = json.decodeFromString<HostStatusDto>(
            """{"mode":"normal","hostResources":null,"servers":null}""",
        )
        assertNull(explicitNull.hostResources)
        assertNull(explicitNull.servers)

        val emptyServers = json.decodeFromString<HostStatusDto>(
            """{"mode":"normal","servers":[]}""",
        )
        assertNotNull(emptyServers.servers)
        assertTrue(emptyServers.servers!!.isEmpty())

        val populated = json.decodeFromString<HostStatusDto>(
            """
            {
              "mode": "normal",
              "hostResources": {
                "hostName": "테스트 Mac",
                "cpuCores": 12,
                "loadAvg1m": 11.2,
                "cpuBusyRatio": 0.93,
                "overloaded": true,
                "pressureKind": "cpu",
                "memoryTotalBytes": 34359738368,
                "memoryUsedBytes": 20000000000,
                "diskTotalBytes": 500000000000,
                "diskFreeBytes": 12000000000,
                "diskLow": false,
                "waitingTasksCount": 2,
                "sampledAt": "2026-12-26T00:00:00Z"
              },
              "servers": [
                {"port": 5173, "host": "localhost", "url": "http://localhost:5173", "label": "web", "source": "project", "projectId": "p1"}
              ]
            }
            """.trimIndent(),
        )
        assertEquals("cpu", populated.hostResources?.pressureKind)
        assertEquals(2, populated.hostResources?.waitingTasksCount)
        assertEquals(1, populated.servers?.size)
        assertEquals("p1", populated.servers?.single()?.projectId)
    }

    @Test
    fun realtimeParserPreservesOmittedAndNullServersAndDistinguishesEmptyArray() {
        val omittedFrame = """
            {
              "type": "events",
              "events": [
                {
                  "type": "host.resources.changed",
                  "payload": {
                    "hostResources": {
                      "hostName": "Desk",
                      "cpuCores": 8,
                      "overloaded": true,
                      "pressureKind": "cpu",
                      "diskLow": false,
                      "waitingTasksCount": 1,
                      "sampledAt": "2026-12-26T00:00:00Z"
                    }
                  }
                }
              ]
            }
        """.trimIndent()
        val omittedEvents = HostResourcesRealtimeParser.parseFrames(omittedFrame, fallbackNowMs = 1000L)
        assertEquals(1, omittedEvents.size)
        assertEquals("cpu", omittedEvents[0].hostResources.pressureKind)
        assertNull(omittedEvents[0].servers)

        val nullServersFrame = """
            {
              "type": "host.resources.changed",
              "payload": {
                "hostResources": {
                  "cpuCores": 8,
                  "overloaded": false,
                  "pressureKind": "memory",
                  "diskLow": false,
                  "waitingTasksCount": 0,
                  "sampledAt": "2026-12-26T00:00:05Z"
                },
                "servers": null
              }
            }
        """.trimIndent()
        val nullEvents = HostResourcesRealtimeParser.parseFrames(nullServersFrame, fallbackNowMs = 2000L)
        assertEquals(1, nullEvents.size)
        assertNull(nullEvents[0].servers)

        val emptyServersFrame = """
            {
              "type": "host.resources.changed",
              "payload": {
                "hostResources": {
                  "cpuCores": 8,
                  "overloaded": false,
                  "pressureKind": null,
                  "diskLow": false,
                  "waitingTasksCount": 0,
                  "sampledAt": "2026-12-26T00:00:10Z"
                },
                "servers": []
              }
            }
        """.trimIndent()
        val emptyEvents = HostResourcesRealtimeParser.parseFrames(emptyServersFrame, fallbackNowMs = 3000L)
        assertEquals(1, emptyEvents.size)
        assertNotNull(emptyEvents[0].servers)
        assertTrue(emptyEvents[0].servers!!.isEmpty())

        val unrelatedFrame = """{"type":"events","events":[{"type":"session.updated","payload":{"sessionId":"s1"}}]}"""
        assertTrue(HostResourcesRealtimeParser.parseFrames(unrelatedFrame).isEmpty())
    }
}
