package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.api.ChannelPairingsResponseDto
import com.agentflow.mobile.core.network.api.PairedChannelDto
import com.agentflow.mobile.core.network.api.PendingChannelPairingDto
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.domain.repository.ChannelPairingKind
import com.agentflow.mobile.domain.repository.ChannelPairingScope
import com.agentflow.mobile.domain.repository.ChannelPairingStatus
import java.time.Instant
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChannelPairingsMapperTest {
    private val json = NetworkModule.provideJson()

    @Test
    fun mapsPendingAndConnectedToClosedTypedModelAndOmitsAllFreeformAndRawIdentifiers() {
        val rawJson = """
            {
              "pending": [
                {
                  "id": "pend-row-1",
                  "pairingId": "pair_9f8e7d6c5b4a",
                  "status": "pending",
                  "provider": "telegram",
                  "senderId": "8844221100",
                  "displayName": "운영팀 텔레그램",
                  "name": "긴급 텔레그램",
                  "requestedScopes": ["board:read", "action:approve", "board:read"],
                  "allowedProjects": ["proj_alpha_secret", "proj_beta_secret"],
                  "createdAt": "2026-06-01T08:00:00Z",
                  "expiresAt": "2026-06-01T08:15:00Z"
                },
                {
                  "id": "pend-row-expired",
                  "pairingId": "pair_expired_001",
                  "status": "expired",
                  "provider": "slack",
                  "senderId": "U01EXPIRED",
                  "displayName": "만료된 요청",
                  "requestedScopes": ["board:read"]
                }
              ],
              "pairings": [
                {
                  "id": "ch-owner-1",
                  "provider": "slack",
                  "senderId": "U04OWNER99",
                  "displayName": "민수 (운영 채널)",
                  "name": "민수 슬랙",
                  "provenance": "confirm_code",
                  "scopes": ["board:read", "request:start", "run:abort"],
                  "allowedProjects": null,
                  "isOwner": true,
                  "createdAt": "2026-05-01T09:00:00Z",
                  "expiresAt": "2026-12-31T23:59:59Z",
                  "revokedAt": null
                },
                {
                  "id": "ch-member-1",
                  "provider": "discord",
                  "senderId": "5566778899",
                  "displayName": "1234 5678",
                  "scopes": ["board:read"],
                  "allowedProjects": [],
                  "isOwner": false,
                  "expiresAt": "not-a-timestamp",
                  "revokedAt": null
                },
                {
                  "id": "ch-revoked-1",
                  "provider": "discord",
                  "senderId": "998877665544",
                  "displayName": "해제된 채널",
                  "provenance": "confirm_code",
                  "scopes": ["board:read"],
                  "allowedProjects": ["proj_alpha_secret"],
                  "isOwner": false,
                  "createdAt": "2026-05-01T09:00:00Z",
                  "revokedAt": "2026-05-10T10:00:00Z"
                },
                {
                  "id": "ch-revoked-status",
                  "provider": "matrix",
                  "senderId": "@old:matrix.example",
                  "displayName": "비활성 매트릭스",
                  "scopes": ["board:read"],
                  "status": "revoked"
                },
                {
                  "id": "ch-malformed-status",
                  "provider": "webhook",
                  "senderId": "wh-raw-9",
                  "displayName": "010 1234 5678로 연락",
                  "scopes": ["board:read"],
                  "status": "010 1234 5678로 연락"
                }
              ]
            }
        """.trimIndent()

        val dto = json.decodeFromString(ChannelPairingsResponseDto.serializer(), rawJson)
        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        val pending = mapped.pending.single()
        assertEquals(ChannelPairingKind.TELEGRAM, pending.kind)
        assertEquals(ChannelPairingStatus.PENDING, pending.status)
        assertEquals(
            listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.ACTION_APPROVE),
            pending.scopes,
        )
        assertEquals(2, pending.allowedProjectCount)
        assertEquals(Instant.parse("2026-06-01T08:15:00Z").toEpochMilli(), pending.expiresAtEpochMs)

        assertEquals(2, mapped.connected.size)
        val owner = mapped.connected[0]
        assertEquals(ChannelPairingKind.SLACK, owner.kind)
        assertEquals(ChannelPairingStatus.OWNER_CONNECTED, owner.status)
        assertEquals(
            listOf(
                ChannelPairingScope.BOARD_READ,
                ChannelPairingScope.REQUEST_START,
                ChannelPairingScope.RUN_ABORT,
            ),
            owner.scopes,
        )
        assertEquals(0, owner.allowedProjectCount)
        assertEquals(Instant.parse("2026-12-31T23:59:59Z").toEpochMilli(), owner.expiresAtEpochMs)

        val member = mapped.connected[1]
        assertEquals(ChannelPairingKind.DISCORD, member.kind)
        assertEquals(ChannelPairingStatus.CONNECTED, member.status)
        assertEquals(listOf(ChannelPairingScope.BOARD_READ), member.scopes)
        assertEquals(0, member.allowedProjectCount)
        assertNull(member.expiresAtEpochMs)

        val serialized = mapped.toString()
        listOf(
            "pend-row-1",
            "pair_9f8e7d6c5b4a",
            "8844221100",
            "운영팀 텔레그램",
            "긴급 텔레그램",
            "proj_alpha_secret",
            "proj_beta_secret",
            "ch-owner-1",
            "U04OWNER99",
            "민수 (운영 채널)",
            "민수 슬랙",
            "confirm_code",
            "1234 5678",
            "not-a-timestamp",
            "해제된 채널",
            "비활성 매트릭스",
            "만료된 요청",
            "010 1234 5678로 연락",
        ).forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }

    @Test
    fun omitsArbitraryNamesPhoneOtpNumbersSensitiveLabelsAndOrdinaryNames() {
        val untrustedNames = listOf(
            "010 1234 5678로 연락",
            "OTP 123 456",
            "1234 5678",
            "운영팀 텔레그램",
            "민수 (운영 채널)",
            "task-force",
            "desk-ops",
            "AWS EC2 알림",
            "#ops-alerts",
            "@민수",
            "확인 코드 ABCD2345",
            "K7M9-P2Q4",
            "cds_live_secret_token_value",
            "cdc_device_token_12345",
            "afp_exchange_code_12345",
            "pair_abc123456",
            "U04AB12CD",
            "8844221100",
            "+821012345678",
            "@alice:matrix.example.org",
            "Bearer topsecretvalue",
            "https://user:secret@host.ts.net/hook",
        )

        val payload = buildJsonObject {
            putJsonArray("pending") {
                untrustedNames.forEachIndexed { idx, rawName ->
                    add(
                        buildJsonObject {
                            put("id", "pid-$idx")
                            put("pairingId", "pair-id-$idx")
                            put("status", "pending")
                            put("provider", "telegram")
                            put("senderId", "sender-raw-$idx")
                            put("displayName", rawName)
                            put("name", rawName)
                            put("channelName", rawName)
                            putJsonArray("requestedScopes") { add(JsonPrimitive("board:read")) }
                        },
                    )
                }
            }
            putJsonArray("pairings") {
                untrustedNames.forEachIndexed { idx, rawName ->
                    add(
                        buildJsonObject {
                            put("id", "cid-$idx")
                            put("provider", "slack")
                            put("senderId", "sender-raw-$idx")
                            put("displayName", rawName)
                            put("name", rawName)
                            put("channelName", rawName)
                            putJsonArray("scopes") { add(JsonPrimitive("board:read")) }
                        },
                    )
                }
            }
        }

        val dto = json.decodeFromString(ChannelPairingsResponseDto.serializer(), payload.toString())
        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(untrustedNames.size, mapped.pending.size)
        assertEquals(
            List(untrustedNames.size) { ChannelPairingKind.TELEGRAM },
            mapped.pending.map { it.kind },
        )
        assertEquals(
            List(untrustedNames.size) { ChannelPairingStatus.PENDING },
            mapped.pending.map { it.status },
        )

        assertEquals(untrustedNames.size, mapped.connected.size)
        assertEquals(
            List(untrustedNames.size) { ChannelPairingKind.SLACK },
            mapped.connected.map { it.kind },
        )
        assertEquals(
            List(untrustedNames.size) { ChannelPairingStatus.CONNECTED },
            mapped.connected.map { it.status },
        )

        val serialized = mapped.toString()
        untrustedNames.forEach { omitted ->
            assertFalse("omitted text leaked: $omitted", serialized.contains(omitted))
        }
        assertFalse(serialized.contains("sender-raw-"))
        assertFalse(serialized.contains("pair-id-"))
    }

    @Test
    fun mapsClosedKnownChannelKindsAndFallsBackUnknownOrMalformedTypesToUnknown() {
        assertEquals(ChannelPairingKind.TELEGRAM, ChannelPairingsMapper.mapProviderKind("telegram"))
        assertEquals(ChannelPairingKind.SLACK, ChannelPairingsMapper.mapProviderKind("  SLACK  "))
        assertEquals(ChannelPairingKind.DISCORD, ChannelPairingsMapper.mapProviderKind("Discord"))
        assertEquals(ChannelPairingKind.WHATSAPP, ChannelPairingsMapper.mapProviderKind("whatsapp"))
        assertEquals(ChannelPairingKind.MATRIX, ChannelPairingsMapper.mapProviderKind("matrix"))
        assertEquals(ChannelPairingKind.WEBHOOK, ChannelPairingsMapper.mapProviderKind("webhook"))

        val malformedProviders = listOf(
            null,
            "",
            "   ",
            "unknown_bridge",
            "010 1234 5678로 연락",
            "OTP 123 456",
            "1234 5678",
            "slack\u200B",
            "telegram/evil",
            "텔레그램",
            "<script>",
        )

        val dto = ChannelPairingsResponseDto(
            pending = malformedProviders.mapIndexed { idx, rawProvider ->
                PendingChannelPairingDto(
                    id = "mal-p-$idx",
                    pairingId = "mal-pair-$idx",
                    status = "pending",
                    provider = rawProvider,
                    requestedScopes = listOf("custom:scope", "OTP 123 456"),
                    expiresAt = "010 1234 5678로 연락",
                )
            },
            pairings = malformedProviders.mapIndexed { idx, rawProvider ->
                PairedChannelDto(
                    id = "mal-c-$idx",
                    provider = rawProvider,
                    scopes = listOf("board:read", "future:perm"),
                    allowedProjects = emptyList(),
                )
            },
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(malformedProviders.size, mapped.pending.size)
        mapped.pending.forEach { item ->
            assertEquals(ChannelPairingKind.UNKNOWN, item.kind)
            assertEquals(ChannelPairingStatus.PENDING, item.status)
            assertEquals(listOf(ChannelPairingScope.OTHER), item.scopes)
            assertNull(item.expiresAtEpochMs)
        }

        assertEquals(malformedProviders.size, mapped.connected.size)
        mapped.connected.forEach { item ->
            assertEquals(ChannelPairingKind.UNKNOWN, item.kind)
            assertEquals(ChannelPairingStatus.CONNECTED, item.status)
            assertEquals(
                listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.OTHER),
                item.scopes,
            )
            assertEquals(0, item.allowedProjectCount)
        }

        val serialized = mapped.toString()
        malformedProviders.filterNotNull().filter { it.isNotBlank() }.forEach { forbidden ->
            assertFalse("malformed provider leaked: $forbidden", serialized.contains(forbidden))
        }
        assertFalse(serialized.contains("custom:scope"))
        assertFalse(serialized.contains("future:perm"))
    }

    @Test
    fun deduplicatesPendingEntryWhenPairingsSharesRowIdWithDifferentPairingId() {
        val dto = ChannelPairingsResponseDto(
            pending = listOf(
                PendingChannelPairingDto(
                    id = "pend-row-2",
                    pairingId = "pair_unique_2",
                    status = "pending",
                    provider = "whatsapp",
                    requestedScopes = listOf("board:read"),
                ),
            ),
            pairings = listOf(
                PairedChannelDto(
                    id = "pend-row-2",
                    provider = "whatsapp",
                    scopes = listOf("board:read"),
                    status = "pending",
                ),
            ),
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        assertEquals(ChannelPairingKind.WHATSAPP, mapped.pending.single().kind)
        assertEquals(ChannelPairingStatus.PENDING, mapped.pending.single().status)
        assertEquals(0, mapped.connected.size)
        assertFalse(mapped.toString().contains("pend-row-2"))
        assertFalse(mapped.toString().contains("pair_unique_2"))
    }

    @Test
    fun rejectsStructurallyEmptyPairedAndPendingItemsWhileKeepingIdentifiedUnknownAndStatuslessRecords() {
        listOf(
            """{"pairings":[{}]}""",
            """{"pending":[{}]}""",
        ).forEach { rawJson ->
            val failed = runCatching {
                val dto = json.decodeFromString(ChannelPairingsResponseDto.serializer(), rawJson)
                ChannelPairingsMapper.map(dto)
            }.isFailure
            assertTrue("expected failure for $rawJson", failed)
        }

        val validJson = """
            {
              "pending": [
                {
                  "id": "pend-statusless-1",
                  "pairingId": "pair-statusless-1",
                  "provider": "custom_bridge_alpha",
                  "requestedScopes": ["board:read"]
                }
              ],
              "pairings": [
                {
                  "id": "conn-statusless-1",
                  "provider": "custom_bridge_beta",
                  "scopes": ["board:read"]
                }
              ]
            }
        """.trimIndent()

        val dto = json.decodeFromString(ChannelPairingsResponseDto.serializer(), validJson)
        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        assertEquals(ChannelPairingKind.UNKNOWN, mapped.pending.single().kind)
        assertEquals(ChannelPairingStatus.PENDING, mapped.pending.single().status)
        assertEquals(listOf(ChannelPairingScope.BOARD_READ), mapped.pending.single().scopes)

        assertEquals(1, mapped.connected.size)
        assertEquals(ChannelPairingKind.UNKNOWN, mapped.connected.single().kind)
        assertEquals(ChannelPairingStatus.CONNECTED, mapped.connected.single().status)
        assertEquals(listOf(ChannelPairingScope.BOARD_READ), mapped.connected.single().scopes)
        assertEquals(0, mapped.connected.single().allowedProjectCount)

        val serialized = mapped.toString()
        listOf(
            "pend-statusless-1",
            "pair-statusless-1",
            "custom_bridge_alpha",
            "conn-statusless-1",
            "custom_bridge_beta",
        ).forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }

    @Test
    fun deduplicatesPendingAliasesTransitivelyAcrossPendingAndPairingsAndKeepsFirstRepresentative() {
        val dto = ChannelPairingsResponseDto(
            pending = listOf(
                PendingChannelPairingDto(
                    id = "row-alias-a",
                    pairingId = "pair-alias-p",
                    status = "pending",
                    provider = "telegram",
                    requestedScopes = listOf("board:read"),
                ),
                PendingChannelPairingDto(
                    id = "row-alias-b",
                    pairingId = "pair-alias-p",
                    status = "pending",
                    provider = "slack",
                    requestedScopes = listOf("action:approve"),
                ),
            ),
            pairings = listOf(
                PairedChannelDto(
                    id = "row-alias-b",
                    provider = "discord",
                    scopes = listOf("run:abort"),
                    status = "pending",
                ),
            ),
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        assertEquals(ChannelPairingKind.TELEGRAM, mapped.pending.single().kind)
        assertEquals(ChannelPairingStatus.PENDING, mapped.pending.single().status)
        assertEquals(listOf(ChannelPairingScope.BOARD_READ), mapped.pending.single().scopes)
        assertEquals(0, mapped.connected.size)

        val serialized = mapped.toString()
        listOf("row-alias-a", "row-alias-b", "pair-alias-p").forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }

    @Test
    fun resolvesPendingAliasesRegardlessOfBridgeOrderingWithoutMergingUnrelatedIds() {
        val dto = ChannelPairingsResponseDto(
            pending = listOf(
                PendingChannelPairingDto(
                    id = "bridge-id-a",
                    pairingId = "bridge-pair-1",
                    status = "pending",
                    provider = "telegram",
                    requestedScopes = listOf("board:read"),
                ),
                PendingChannelPairingDto(
                    id = "bridge-id-b",
                    pairingId = "bridge-pair-2",
                    status = "pending",
                    provider = "slack",
                    requestedScopes = listOf("action:approve"),
                ),
                PendingChannelPairingDto(
                    id = "unrelated-id-c",
                    pairingId = "unrelated-pair-3",
                    status = "pending",
                    provider = "discord",
                    requestedScopes = listOf("request:start"),
                ),
                PendingChannelPairingDto(
                    id = "bridge-id-a",
                    pairingId = "bridge-pair-2",
                    status = "pending",
                    provider = "whatsapp",
                    requestedScopes = listOf("run:abort"),
                ),
            ),
            pairings = listOf(
                PairedChannelDto(
                    id = "bridge-id-b",
                    provider = "matrix",
                    scopes = listOf("board:read"),
                    status = "pending",
                ),
                PairedChannelDto(
                    id = "unrelated-id-d",
                    provider = "webhook",
                    scopes = listOf("action:approve"),
                    status = "pending",
                ),
            ),
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(3, mapped.pending.size)
        assertEquals(ChannelPairingKind.TELEGRAM, mapped.pending[0].kind)
        assertEquals(ChannelPairingStatus.PENDING, mapped.pending[0].status)
        assertEquals(listOf(ChannelPairingScope.BOARD_READ), mapped.pending[0].scopes)

        assertEquals(ChannelPairingKind.DISCORD, mapped.pending[1].kind)
        assertEquals(ChannelPairingStatus.PENDING, mapped.pending[1].status)
        assertEquals(listOf(ChannelPairingScope.REQUEST_START), mapped.pending[1].scopes)

        assertEquals(ChannelPairingKind.WEBHOOK, mapped.pending[2].kind)
        assertEquals(ChannelPairingStatus.PENDING, mapped.pending[2].status)
        assertEquals(listOf(ChannelPairingScope.ACTION_APPROVE), mapped.pending[2].scopes)

        assertEquals(0, mapped.connected.size)

        val serialized = mapped.toString()
        listOf(
            "bridge-id-a",
            "bridge-id-b",
            "bridge-pair-1",
            "bridge-pair-2",
            "unrelated-id-c",
            "unrelated-pair-3",
            "unrelated-id-d",
        ).forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }
}
