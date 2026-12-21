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

    @Test
    fun blocksEmbeddedSensitiveCodesAtPunctuationBracketsKoreanPunctuationAndSplitFormats() {
        val adversarialInputs = listOf(
            "확인 코드:ABCD2345",
            "확인 코드：ABCD2345",
            "확인코드(ABCD2345)",
            "확인코드[ABCD2345]",
            "확인코드{ABCD2345}",
            "확인코드<ABCD2345>",
            "운영팀(ABCD2345)알림",
            "확인 코드「ABCD2345」",
            "확인 코드『ABCD2345』",
            "확인 코드【ABCD2345】",
            "확인 코드〈ABCD2345〉",
            "확인 코드《ABCD2345》",
            "확인 코드（ABCD2345）",
            "확인 코드［ABCD2345］",
            "확인 코드·ABCD2345",
            "확인 코드ㆍABCD2345",
            "확인 코드•ABCD2345",
            "확인 코드、ABCD2345",
            "확인 코드“ABCD2345”",
            "확인코드ABCD2345",
            "확인 코드:K7M9-P2Q4",
            "확인코드(K7M9-P2Q4)",
            "확인코드「K7M9-P2Q4」",
            "확인 코드:K7M9 - P2Q4",
            "확인 코드:K7M9\u2013P2Q4",
            "확인 코드:K7M9\u2014P2Q4",
            "확인 코드:ABCD 2345",
            "확인 코드:K7M9 P2Q4",
            "확인 코드(ABCD 2345)",
            "확인 코드「K7M9·P2Q4」",
            "확인 코드:K7M9/P2Q4",
            "확인 코드:K7M9_P2Q4",
            "확인 코드:K7M9,P2Q4",
            "확인 코드:「ABCD」「2345」",
            "확인 코드:[K7M9][P2Q4]",
            "확인 코드:(ABCD)-(2345)",
            "확인 코드:K7M-9P2",
            "확인 코드:AB12-CD34-EF56",
            "확인 코드:AB CD 23 45",
            "확인 코드:A B C D 2 3 4 5",
            "확인 코드:k7m9-p2q4",
            "채널:U04AB12CD",
            "채널(U04AB12CD)",
            "채널「U04AB12CD」",
            "채널(@alice:matrix.example.org)",
            "매트릭스:@alice:matrix.example.org",
            "봇:123456789:ABCDefGhIjKlMnOpQrStUvWxYz",
            "식별자(550e8400-e29b-41d4-a716-446655440000)",
            "해시「0123456789abcdef0123456789abcdef」",
            "연락처:+82-10-1234-5678",
            "연락처(010-1234-5678)",
            "연락처:(010) 1234-5678",
            "코드「123-456」",
            "키:sk-ant-api03-secretvalue",
            "키(cds_live_secret_token_value)",
            "키「pair_abc123456」",
            "토큰:eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjMifQ",
            "인증:Bearer topsecretvalue",
            "인증(Basic dXNlcjpwYXNz)",
            "인증「Basic YWRtaW46c2VjcmV0==」",
            "인증:Basic admin:secret",
            "Authorization: Basic secretvalue",
            "설정(token=abc12345)",
            "설정「api_key=xyz98765」",
            "설정:password:mysecret99",
            "웹훅:https://user:secret@host.ts.net/hook",
            "토큰「aB1cD2eF3gH4iJ5kL6mN7oP8」",
            "운영:sender-raw-998877",
            "운영「sender-raw-998877」",
            "확인 코드：\uFF21\uFF22\uFF23\uFF24\uFF12\uFF13\uFF14\uFF15",
            "확인 코드:AB\u200BCD2345",
            "확인 코드:AB\u200DCD2345",
            "확인 코드:AB\u00ADCD2345",
            "확인 코드\u3000ABCD2345",
            "sk\u200B-ant-api03-secretvalue",
            "운영:sender\u200B-raw-998877",
        )

        val dto = ChannelPairingsResponseDto(
            pending = adversarialInputs.mapIndexed { idx, rawName ->
                PendingChannelPairingDto(
                    id = "adv-p-$idx",
                    pairingId = "adv-pair-$idx",
                    status = "pending",
                    provider = "telegram",
                    senderId = "sender-raw-998877",
                    displayName = rawName,
                    requestedScopes = listOf("board:read"),
                )
            },
            pairings = adversarialInputs.mapIndexed { idx, rawName ->
                PairedChannelDto(
                    id = "adv-c-$idx",
                    provider = "slack",
                    senderId = "sender-raw-998877",
                    displayName = rawName,
                    scopes = listOf("board:read"),
                )
            },
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(adversarialInputs.size, mapped.pending.size)
        mapped.pending.forEachIndexed { idx, item ->
            assertEquals("pending leaked input[$idx]: ${adversarialInputs[idx]}", "Telegram 페어링 요청", item.displayLabel)
        }

        assertEquals(adversarialInputs.size, mapped.connected.size)
        mapped.connected.forEachIndexed { idx, item ->
            assertEquals("connected leaked input[$idx]: ${adversarialInputs[idx]}", "Slack 연결", item.displayLabel)
        }

        val serialized = mapped.toString()
        listOf("ABCD2345", "K7M9", "P2Q4", "dXNlcjpwYXNz", "sender-raw-998877").forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }

    @Test
    fun preservesOrdinaryLabelsNotBlockedBySubstringChecks() {
        val safeLabels = listOf(
            "task-force",
            "desk-ops",
            "risk-팀",
            "Basic 플랜 채널",
            "Basic Plan",
            "Basic Support",
            "Basic AgentFlow",
            "task_force",
            "desk_ops",
            "apk_release",
            "repair_team",
            "sk-팀",
            "heyjude",
            "백엔드: 알림 채널",
            "운영팀·배포",
            "「공지」 배포 채널",
            "팀 2026",
            "QA 2026",
            "OPS 101",
            "운영팀 (2026)",
            "24/7 운영팀",
            "#ops-alerts",
            "@민수",
        )

        val dto = ChannelPairingsResponseDto(
            pending = safeLabels.mapIndexed { idx, label ->
                PendingChannelPairingDto(
                    id = "safe-p-$idx",
                    pairingId = "safe-pair-$idx",
                    status = "pending",
                    provider = "telegram",
                    senderId = "safe-sender-$idx",
                    displayName = label,
                    requestedScopes = listOf("board:read"),
                )
            },
            pairings = safeLabels.mapIndexed { idx, label ->
                PairedChannelDto(
                    id = "safe-c-$idx",
                    provider = "slack",
                    senderId = "safe-sender-$idx",
                    displayName = label,
                    scopes = listOf("board:read"),
                )
            },
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(safeLabels, mapped.pending.map { it.displayLabel })
        assertEquals(safeLabels, mapped.connected.map { it.displayLabel })
    }

    @Test
    fun deduplicatesPendingEntryWhenPairingsSharesRowIdWithDifferentPairingId() {
        val dto = ChannelPairingsResponseDto(
            pending = listOf(
                PendingChannelPairingDto(
                    id = "pend-row-2",
                    pairingId = "pair_unique_2",
                    status = "pending",
                    provider = "telegram",
                    senderId = "tg-raw-2",
                    displayName = "task-force",
                    requestedScopes = listOf("board:read"),
                ),
            ),
            pairings = listOf(
                PairedChannelDto(
                    id = "pend-row-2",
                    provider = "telegram",
                    senderId = "tg-raw-2",
                    displayName = "중복 대기 항목",
                    scopes = listOf("board:read"),
                    status = "pending",
                ),
            ),
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(1, mapped.pending.size)
        assertEquals("task-force", mapped.pending.single().displayLabel)
        assertEquals(0, mapped.connected.size)
    }

    @Test
    fun blocksAllLetterAndArbitraryPunctuationSplitConfirmationCodesAndSensitiveContext() {
        val blockedInputs = listOf(
            "확인 코드:ABCD EFGH",
            "확인 코드:ABCD/EFGH",
            "확인 코드:K7M9#P2Q4",
            "확인 코드:K7M9(P2Q4",
            "확인 코드:K7M9(P2Q4)",
            "확인 코드:ABCD#EFGH",
            "확인 코드:K7M9!P2Q4",
            "확인 코드 안내",
            "Confirmation Code: ABCD EFGH",
            "pairing code: K7M9#P2Q4",
            "코드:ABCD EFGH",
            "ABCD/EFGH",
            "K7M9#P2Q4",
            "K7M9(P2Q4",
            "연락처:010 1234 5678",
            "연락처:+82 10 1234 5678",
            "연락처:(010) 1234 5678",
            "연락처:+1 (415) 555-0199",
        )

        val dto = ChannelPairingsResponseDto(
            pending = blockedInputs.mapIndexed { idx, rawName ->
                PendingChannelPairingDto(
                    id = "r2-p-$idx",
                    pairingId = "r2-pair-$idx",
                    status = "pending",
                    provider = "telegram",
                    senderId = "r2-sender-$idx",
                    displayName = rawName,
                    requestedScopes = listOf("board:read"),
                )
            },
            pairings = blockedInputs.mapIndexed { idx, rawName ->
                PairedChannelDto(
                    id = "r2-c-$idx",
                    provider = "slack",
                    senderId = "r2-sender-$idx",
                    displayName = rawName,
                    scopes = listOf("board:read"),
                )
            },
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(blockedInputs.size, mapped.pending.size)
        mapped.pending.forEachIndexed { idx, item ->
            assertEquals("pending leaked input[$idx]: ${blockedInputs[idx]}", "Telegram 페어링 요청", item.displayLabel)
        }

        assertEquals(blockedInputs.size, mapped.connected.size)
        mapped.connected.forEachIndexed { idx, item ->
            assertEquals("connected leaked input[$idx]: ${blockedInputs[idx]}", "Slack 연결", item.displayLabel)
        }

        val serialized = mapped.toString()
        listOf("ABCD", "EFGH", "K7M9", "P2Q4", "확인 코드", "010 1234 5678", "555-0199").forEach { forbidden ->
            assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
        }
    }

    @Test
    fun preservesScheduleAcronymAndOpsLabelsWithoutFalsePositives() {
        val safeLabels = listOf(
            "2026 12월 배포",
            "2026 1분기 회고",
            "AWS EC2 알림",
            "K8S OPS",
            "AWS EC2 RDS",
            "desk-ops",
            "2026 12 배포",
            "2026 12 21 배포",
            "AWS EC2 V2",
            "코드 리뷰 채널",
        )

        val dto = ChannelPairingsResponseDto(
            pending = safeLabels.mapIndexed { idx, label ->
                PendingChannelPairingDto(
                    id = "r2-safe-p-$idx",
                    pairingId = "r2-safe-pair-$idx",
                    status = "pending",
                    provider = "telegram",
                    senderId = "r2-safe-sender-$idx",
                    displayName = label,
                    requestedScopes = listOf("board:read"),
                )
            },
            pairings = safeLabels.mapIndexed { idx, label ->
                PairedChannelDto(
                    id = "r2-safe-c-$idx",
                    provider = "slack",
                    senderId = "r2-safe-sender-$idx",
                    displayName = label,
                    scopes = listOf("board:read"),
                )
            },
        )

        val mapped = ChannelPairingsMapper.map(dto)

        assertEquals(safeLabels, mapped.pending.map { it.displayLabel })
        assertEquals(safeLabels, mapped.connected.map { it.displayLabel })
    }
}
