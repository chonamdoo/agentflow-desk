package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.core.model.serverErrorReasonKo
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

internal object OutboundSendWire {
    fun requestBody(item: BotApprovalItem, previewWire: String): String = buildJsonObject {
        put("approvalId", item.approvalId)
        put("botId", item.botId)
        put("runId", item.runId)
        put("policyEpoch", item.descriptor.policyEpoch)
        put("preview", Json.parseToJsonElement(previewWire))
        put("requestAgainOnFailure", true)
    }.toString()

    fun read(httpCode: Int, rawBody: String?): OutboundSendResult {
        val root = runCatching { Json.parseToJsonElement(rawBody.orEmpty()) }.getOrNull() as? JsonObject
        val delivery = root?.get("delivery") as? JsonObject
        val error = root?.get("error") as? JsonObject
        val code = error.text("code")
        if (delivery != null) {
            val answeredBefore = code == CLOSED_CODE
            val reason = delivery.text("reasonCode")?.let(DELIVERY_REASONS_KO::get)
                ?: error.text("message").takeUnless { answeredBefore }
                ?: delivery.text("reason")
                ?: delivery.text("reasonCode")
                ?: code.takeUnless { answeredBefore }
            return when (delivery.text("state")) {
                "sent" -> OutboundSendResult.Sent(delivery.text("deliveredAt"))
                "not_sent" -> OutboundSendResult.NotSent(
                    reason = code?.let(SEND_REASONS_KO::get) ?: reason ?: NO_REASON_KO,
                    retryApprovalId = delivery.text("retryApprovalId"),
                )
                else -> OutboundSendResult.Unknown(reason)
            }
        }
        if (httpCode in 200..299) {
            val accepted = (root?.get("ok") as? JsonPrimitive)?.booleanOrNull == true
            return if (accepted) OutboundSendResult.Sent(root.text("deliveredAt")) else OutboundSendResult.Unknown()
        }
        val reason = reasonKo(httpCode, code, error.text("message"))
        return when {
            code == CLOSED_CODE -> OutboundSendResult.NotSent(CLOSED_REASON_KO)
            code == EXPIRED_CODE -> OutboundSendResult.NotSent(EXPIRED_REASON_KO)
            code != null && (code in NEVER_LEFT_CODES || code.startsWith("egress_")) -> OutboundSendResult.NotSent(reason)
            httpCode >= 500 -> OutboundSendResult.Unknown(reason)
            else -> OutboundSendResult.Refused(reason)
        }
    }

    private fun JsonObject?.text(key: String): String? =
        (this?.get(key) as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }

    private fun reasonKo(httpCode: Int, code: String?, message: String?): String = when {
        code == null -> message ?: "서버가 까닭을 알려 주지 않았어요 (HTTP $httpCode)"
        else -> SEND_REASONS_KO[code] ?: serverErrorReasonKo(code) ?: message?.let { "$it ($code)" } ?: code
    }

    private const val NO_REASON_KO = "서버가 까닭을 알려 주지 않았어요"
    private val NEVER_LEFT_CODES = setOf("upstream_resolve_failed", "ssrf_blocked")
    private const val CLOSED_CODE = "approval_already_consumed"
    private const val CLOSED_REASON_KO = "이미 끝났거나 거절된 요청이라 보내기를 시작하지 않았습니다."
    private const val EXPIRED_CODE = "approval_expired"
    private const val EXPIRED_REASON_KO = "유효 시간이 지나 보내지 않았습니다. 새 요청이 필요해요."
    private val DELIVERY_REASONS_KO = mapOf(
        "approval_closed" to CLOSED_REASON_KO,
        "result_not_recorded" to "보내기를 시작했지만 결과가 기록되지 않았습니다.",
        "gate_closed_before_dispatch" to "보내기 직전에 보낼 수 없게 되어 보내지 않았습니다.",
    )
    private val SEND_REASONS_KO = mapOf(
        "approval_not_approved" to "승인된 요청이 아니라 보내지 않았습니다.",
        "approval_scope_mismatch" to "승인한 봇이나 받는 곳과 달라 보내지 않았습니다.",
        "payload_hash_mismatch" to "승인한 내용과 달라 보내지 않았습니다.",
        "policy_epoch_mismatch" to "승인한 뒤 봇 설정이 바뀌어 보내지 않았습니다.",
        "binding_not_found" to "이 봇이 메신저에 연결되어 있지 않습니다. 컴퓨터에서 연결해 주세요.",
        "binding_send_forbidden" to "이 봇은 이 메신저로 보낼 수 없게 되어 있습니다. 컴퓨터에서 권한을 확인해 주세요.",
        "bot_not_active" to "봇이 멈춰 있어 보내지 않았습니다.",
        "estop_active" to "전체 봇 멈춤이 켜져 있어 보내지 않았습니다.",
        "connector_not_found" to "메신저 연결을 찾을 수 없습니다. 컴퓨터에서 확인해 주세요.",
        "connector_credentials_missing" to "메신저 로그인 정보가 없습니다. 컴퓨터에서 다시 연결해 주세요.",
        "personal_action_approval_required" to "개인 계정으로 보내는 메시지라 여기서는 보낼 수 없습니다.",
        "attachments_unsupported" to "이 메신저로는 첨부 파일을 보낼 수 없습니다.",
    )
}
