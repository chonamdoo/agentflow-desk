package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.api.ChannelPairingsResponseDto
import com.agentflow.mobile.core.network.api.PairedChannelDto
import com.agentflow.mobile.core.network.api.PendingChannelPairingDto
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ChannelPairingsMapperTest {
    @Test
    fun mapsPendingAndConnectedWithSafeHumanLabelsAndExcludesRevoked() {
        val dto = ChannelPairingsResponseDto(
            pending = listOf(
                PendingChannelPairingDto(
                    id = "pend-row-1",
                    pairingId = "pair_9f8e7d6c5b4a",
                    status = "pending",
                    provider = "telegram",
                    senderId = "8844221100",
                    displayName = "운영팀 텔레그램",
                    requestedScopes = listOf("board:read", "action:approve", "board:read"),
                    allowedProjects = listOf("proj_alpha_secret", "proj_beta_secret"),
                    createdAt = "2026-06-01T08:00:00Z",
                    expiresAt = "2026-06-01T08:15:00Z",
                ),
                PendingChannelPairingDto(
                    id = "pend-row-expired",
                    pairingId = "pair_expired_001",
                    status = "expired",
                    provider = "slack",
                    senderId = "U01EXPIRED",
                    displayName = "만료된 요청",
                    requestedScopes = listOf("board:read"),
                ),
            ),
            pairings = listOf(
                PairedChannelDto(
                    id = "ch-owner-1",
                    provider = "slack",
                    senderId = "U04OWNER99",
                    displayName = "민수 (운영 채널)",
                    provenance = "confirm_code",
                    scopes = listOf("board:read", "request:start", "run:abort"),
                    allowedProjects = null,
                    isOwner = true,
                    createdAt = "2026-05-01T09:00:00Z",
                    expiresAt = "2026-12-31T23:59:59Z",
                    revokedAt = null,
                ),
                PairedChannelDto(
                    id = "ch-revoked-1",
                    provider = "discord",
                    senderId = "998877665544",
                    displayName = "해제된 채널",
                    provenance = "confirm_code",
                    scopes = listOf("board:read"),
                    allowedProjects = listOf("proj_alpha_secret"),
                    isOwner = false,
                    createdAt = "2026-05-01T09:00:00Z",
                    revokedAt = "2026-05-10T10:00:00Z",
                ),
                PairedChannelDto(
                    id = "ch-revoked-status",
                    provider = "matrix",
                    senderId = "@old:matrix.example",
                    displayName = "비활성 매트릭스",
                    scopes = listOf("board:read"),
                    status = "revoked",
                ),
            ),
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        val pending = mapped.pending.single()
        assertEquals("Telegram", pending.providerLabel)
        assertEquals("운영팀 텔레그램", pending.displayLabel)
        assertEquals(listOf("보드 조회", "승인 처리"), pending.scopeLabels)
        assertEquals("허용 프로젝트 2개", pending.projectScopeLabel)
        assertEquals(Instant.parse("2026-06-01T08:15:00Z").toEpochMilli(), pending.expiresAtEpochMs)
        assertFalse(pending.isOwner)

        assertEquals(1, mapped.connected.size)
        val connected = mapped.connected.single()
        assertEquals("Slack", connected.providerLabel)
        assertEquals("민수 (운영 채널)", connected.displayLabel)
        assertEquals(listOf("보드 조회", "작업 요청", "실행 중단"), connected.scopeLabels)
        assertEquals("모든 프로젝트", connected.projectScopeLabel)
        assertEquals(Instant.parse("2026-12-31T23:59:59Z").toEpochMilli(), connected.expiresAtEpochMs)
        assertTrue(connected.isOwner)

        val serialized = mapped.toString()
        listOf(
            "pend-row-1",
            "pair_9f8e7d6c5b4a",
            "8844221100",
            "proj_alpha_secret",
            "proj_beta_secret",
            "ch-owner-1",
            "U04OWNER99",
            "confirm_code",
            "해제된 채널",
            "비활성 매트릭스",
            "만료된 요청",
        ).forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }

    @Test
    fun stripsRawIdsCredentialsTokensAndConfirmationCodesFromDisplayNames() {
        val unsafeInputs = listOf(
            "U04AB12CD",
            "8844221100",
            "+821012345678",
            "pair_abc123456",
            "ABCD2345",
            "K7M9-P2Q4",
            "확인 코드 ABCD2345",
            "cds_live_secret_token_value",
            "cdc_device_token_12345",
            "afp_exchange_code_12345",
            "sk-ant-api03-secretvalue",
            "xoxb-123456789-abcdef",
            "ghp_abcdefghijklmnopqrstuvwxyz1234",
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjMifQ",
            "Bearer topsecretvalue",
            "550e8400-e29b-41d4-a716-446655440000",
            "0123456789abcdef0123456789abcdef",
            "@alice:matrix.example.org",
            "123456789:ABCDefGhIjKlMnOpQrStUvWxYz",
            "https://user:secret@host.ts.net/hook",
            "운영 sender-raw-998877",
        )

        val dto = ChannelPairingsResponseDto(
            pending = unsafeInputs.mapIndexed { idx, rawName ->
                PendingChannelPairingDto(
                    id = "pid-$idx",
                    pairingId = "pair-id-$idx",
                    status = "pending",
                    provider = "telegram",
                    senderId = "sender-raw-998877",
                    displayName = rawName,
                    requestedScopes = listOf("board:read"),
                )
            },
            pairings = unsafeInputs.mapIndexed { idx, rawName ->
                PairedChannelDto(
                    id = "cid-$idx",
                    provider = "slack",
                    senderId = "sender-raw-998877",
                    displayName = rawName,
                    scopes = listOf("board:read"),
                )
            },
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(unsafeInputs.size, mapped.pending.size)
        assertTrue(mapped.pending.all { it.displayLabel == "Telegram 페어링 요청" })

        assertEquals(unsafeInputs.size, mapped.connected.size)
        assertTrue(mapped.connected.all { it.displayLabel == "Slack 연결" })
    }

    @Test
    fun preservesSafeHumanLabelsDeduplicatesAndNormalizesControlCharacters() {
        val longName = "운영팀 배포 알림 채널 " + "가".repeat(60)
        val dto = ChannelPairingsResponseDto(
            pending = listOf(
                PendingChannelPairingDto(
                    id = "dup-1",
                    pairingId = "dup-1",
                    status = "pending",
                    provider = "whatsapp",
                    senderId = "wa-raw-1",
                    displayName = "  민수\n\t운영팀  ",
                    requestedScopes = listOf("custom:scope"),
                ),
            ),
            pairings = listOf(
                PairedChannelDto(
                    id = "dup-1",
                    provider = "whatsapp",
                    senderId = "wa-raw-1",
                    displayName = "중복 항목",
                    scopes = listOf("board:read"),
                    status = "pending",
                ),
                PairedChannelDto(
                    id = "ok-1",
                    provider = "unknown_bridge",
                    senderId = "bridge-raw-1",
                    displayName = longName,
                    scopes = listOf("board:read", "future:perm"),
                    allowedProjects = emptyList(),
                ),
            ),
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        assertEquals("WhatsApp", mapped.pending.single().providerLabel)
        assertEquals("민수 운영팀", mapped.pending.single().displayLabel)
        assertEquals(listOf("추가 권한"), mapped.pending.single().scopeLabels)

        assertEquals(1, mapped.connected.size)
        val connected = mapped.connected.single()
        assertEquals("외부 채널", connected.providerLabel)
        assertTrue(connected.displayLabel.endsWith("…"))
        assertTrue(connected.displayLabel.codePointCount(0, connected.displayLabel.length) <= 49)
        assertEquals(listOf("보드 조회", "추가 권한"), connected.scopeLabels)
        assertEquals("모든 프로젝트", connected.projectScopeLabel)
    }
}
