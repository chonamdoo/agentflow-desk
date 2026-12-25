package com.agentflow.mobile

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.OutboundSendPreview
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.domain.approval.ApproveOutboundSendUseCase
import com.agentflow.mobile.domain.approval.OutboundSendRepository
import com.agentflow.mobile.domain.repository.ApprovalRepository
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import kotlinx.collections.immutable.persistentListOf

internal fun sendsNothing(approvals: ApprovalRepository) = ApproveOutboundSendUseCase(
    ResolveApprovalUseCase(approvals),
    object : OutboundSendRepository {
        override suspend fun send(host: HostProfile, item: BotApprovalItem): OutboundSendResult =
            error("Unexpected send of ${item.approvalId}")

        override suspend fun isApprovedAndUnsent(host: HostProfile, item: BotApprovalItem): Boolean =
            error("Unexpected read for ${item.approvalId}")
    },
)

internal fun outboundSendItem(id: String = "send-1", awaitingSend: Boolean = false) = BotApprovalItem(
    approvalId = id,
    botId = "bot-1",
    botDisplayName = "알림 봇",
    runId = "run-1",
    actionId = "connector.send",
    descriptor = ActionDescriptor(
        toolName = "connector.send",
        actionClass = ActionClass.SEND,
        target = "C_TEAM",
        payloadSha256 = "a".repeat(64),
        policyEpoch = 3,
        reversible = false,
        tainted = false,
    ),
    botProseNote = "",
    createdAtEpochMs = 1797077379232L,
    expiresAtEpochMs = 1797078279232L,
    cardId = "card-$id",
    sendPreview = OutboundSendPreview(
        connectorId = "team-chat",
        kind = ExternalConnectorKind.fromWire("acme_chat"),
        accountLabel = "회사 계정",
        recipientsOrTarget = persistentListOf("C_TEAM"),
        bodyPreview = "배포가 끝났어요",
        payloadSha256 = "a".repeat(64),
        wireJson = """{"connectorId":"team-chat","kind":"acme_chat"}""",
        unlistedChannelName = "acme_chat",
    ),
    awaitingSend = awaitingSend,
)
