package com.agentflow.mobile.core.network

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.DevicePresenceRequestDto
import com.agentflow.mobile.core.network.dto.DevicePresenceResponseDto
import com.agentflow.mobile.core.network.dto.DeviceRespondRequestDto
import com.agentflow.mobile.core.network.dto.DeviceRespondResponseDto
import com.agentflow.mobile.core.network.dto.PendingDeviceQueriesResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionApproveResponseDto
import com.agentflow.mobile.core.network.dto.PersonalActionBoundDecisionRequestDto
import com.agentflow.mobile.core.network.dto.PersonalActionsListResponseDto
import com.agentflow.mobile.core.network.dto.PersonalWebHandoffSessionStatusDto
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PersonalAssistDtosTest {

    private val json = NetworkModule.provideJson()

    @Test
    fun devicePresenceAndPendingQueriesMatchServerWireContract() {
        val req = DevicePresenceRequestDto(
            online = true,
            supportedKinds = listOf("calendar_busy", "contact_selected"),
            ttlSecs = 60L,
        )
        val encoded = json.encodeToString(req)
        assertTrue(encoded.contains("\"online\":true"))
        assertTrue(encoded.contains("\"calendar_busy\""))
        assertTrue(encoded.contains("\"contact_selected\""))
        assertFalse(encoded.contains("\"deviceId\""))

        val resp = json.decodeFromString<DevicePresenceResponseDto>(
            """{"deviceId":"dev-1","online":true,"supportedKinds":["calendar_busy","contact_selected"]}""",
        )
        assertEquals("dev-1", resp.deviceId)
        assertTrue(resp.online)
        assertEquals(listOf("calendar_busy", "contact_selected"), resp.supportedKinds)

        val pending = json.decodeFromString<PendingDeviceQueriesResponseDto>(
            """
            {
              "deviceId": "dev-1",
              "requests": [
                {
                  "requestId": "req-cal-1",
                  "deviceId": "dev-1",
                  "botId": "bot-pa",
                  "conversationId": "conv-1",
                  "queryKind": "calendar_busy",
                  "scope": {
                    "timeZone": "Asia/Seoul",
                    "start": "2026-12-20T09:00:00+09:00",
                    "end": "2026-12-20T18:00:00+09:00"
                  },
                  "expiresAt": "2026-12-20T10:00:00Z",
                  "permissionVersion": 3
                },
                {
                  "requestId": "req-contact-1",
                  "deviceId": "dev-1",
                  "botId": "bot-pa",
                  "conversationId": "conv-1",
                  "queryKind": "contact_selected",
                  "scope": {
                    "allowedFields": ["displayName", "phone"]
                  },
                  "expiresAt": "2026-12-20T10:00:00Z",
                  "permissionVersion": 3
                }
              ]
            }
            """.trimIndent(),
        )
        assertEquals(2, pending.requests.size)
        assertEquals("calendar_busy", pending.requests[0].queryKind)
        assertEquals(3L, pending.requests[0].permissionVersion)
        assertEquals("contact_selected", pending.requests[1].queryKind)
    }

    @Test
    fun deviceRespondDeniedOmitsPayloadAndAcceptedEncodesMinimalShape() {
        val denied = DeviceRespondRequestDto(
            requestId = "req-1",
            deviceId = "dev-1",
            permissionVersion = 2L,
            decision = "denied",
            payload = null,
        )
        val deniedJson = json.encodeToString(denied)
        assertFalse(deniedJson.contains("\"payload\""))
        assertTrue(deniedJson.contains("\"decision\":\"denied\""))

        val accepted = DeviceRespondRequestDto(
            requestId = "req-cal-1",
            deviceId = "dev-1",
            permissionVersion = 2L,
            decision = "accepted",
            payload = buildJsonObject {
                put(
                    "busy",
                    buildJsonArray {
                        add(
                            buildJsonObject {
                                put("start", "2026-12-20T01:00:00Z")
                                put("end", "2026-12-20T02:00:00Z")
                            },
                        )
                    },
                )
            },
        )
        val acceptedJson = json.encodeToString(accepted)
        assertTrue(acceptedJson.contains("\"busy\""))
        assertFalse(acceptedJson.contains("title"))
        assertFalse(acceptedJson.contains("description"))

        val resp = json.decodeFromString<DeviceRespondResponseDto>(
            """{"recorded":true,"requestId":"req-cal-1","status":"accepted"}""",
        )
        assertTrue(resp.recorded)
        assertEquals("accepted", resp.status)
    }

    @Test
    fun personalActionsAndWebHandoffDtosDecodeServerWirePayloads() {
        val list = json.decodeFromString<PersonalActionsListResponseDto>(
            """
            {
              "actions": [
                {
                  "actionId": "act-1",
                  "approvalId": "apr-1",
                  "owner": "owner-1",
                  "deviceScope": "any_owner_device",
                  "botId": "bot-pa",
                  "conversationId": "conv-1",
                  "connectionId": "conn-1",
                  "connectorId": "ext-1",
                  "serviceKind": "gmail",
                  "accountId": "alice@example.com",
                  "actionKind": "mail.send",
                  "state": "pending_approval",
                  "canonicalPayloadSha256": "abc123",
                  "effectFingerprint": "fp-1",
                  "effectId": "eff-1",
                  "permissionVersion": 4,
                  "policyEpoch": 1,
                  "expiresAt": 1900000000000,
                  "confirmRepeat": false,
                  "targetRef": "bob@example.com",
                  "preview": {"to":["bob@example.com"],"subject":"일정 확인"},
                  "approvedAt": null,
                  "approvedBy": null,
                  "approvedDevice": null,
                  "createdAt": 1800000000000,
                  "updatedAt": 1800000000000
                }
              ]
            }
            """.trimIndent(),
        )
        assertEquals(1, list.actions.size)
        val item = list.actions[0]
        assertEquals("act-1", item.actionId)
        assertEquals("mail.send", item.actionKind)
        assertNull(item.approvedAt)

        val bound = PersonalActionBoundDecisionRequestDto(
            approvalId = "apr-1",
            canonicalPayloadSha256 = "abc123",
            permissionVersion = 4L,
            effectId = "eff-1",
        )
        val boundObj = json.parseToJsonElement(json.encodeToString(bound)).jsonObject
        assertEquals(setOf("approvalId", "canonicalPayloadSha256", "permissionVersion", "effectId"), boundObj.keys)

        val approveResp = json.decodeFromString<PersonalActionApproveResponseDto>(
            """
            {
              "approved": true,
              "action": {
                "actionId": "act-1",
                "approvalId": "apr-1",
                "state": "pending_approval",
                "approvedAt": 1800000005000,
                "approvedBy": "mobile:standard:dev-a",
                "approvedDevice": "mobile:dev-a"
              }
            }
            """.trimIndent(),
        )
        assertTrue(approveResp.approved)
        assertEquals(1800000005000L, approveResp.action.approvedAt)
        assertEquals("mobile:dev-a", approveResp.action.approvedDevice)

        val handoff = json.decodeFromString<PersonalWebHandoffSessionStatusDto>(
            """
            {
              "ok": true,
              "webSessionId": "ws-1",
              "botId": "bot-pa",
              "siteId": "site-1",
              "origin": "https://portal.example.com",
              "accountId": "acct-1",
              "persistenceMode": "ephemeral",
              "status": "active",
              "expiresAtMs": 1900000000000,
              "version": 2,
              "observedAt": "2026-12-20T10:00:00Z"
            }
            """.trimIndent(),
        )
        assertTrue(handoff.ok)
        assertEquals("ws-1", handoff.webSessionId)
        assertEquals("active", handoff.status)
    }
}
