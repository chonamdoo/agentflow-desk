package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.core.model.serverErrorReasonKo
import com.agentflow.mobile.core.network.api.OutboundSendApi
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.data.mapper.OutboundSendMapper
import com.agentflow.mobile.domain.approval.OutboundSendRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import java.io.IOException
import java.io.InterruptedIOException
import javax.inject.Inject
import javax.inject.Singleton
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody

@Singleton
class OutboundSendRepositoryImpl @Inject constructor(
    private val hosts: HostConnectionRepository,
    private val registry: ActiveHostRegistry,
    private val api: OutboundSendApi,
) : OutboundSendRepository {

    override suspend fun send(host: HostProfile, item: BotApprovalItem): OutboundSendResult {
        if (!MobileScope.isMobileOwner(host.scope)) {
            return OutboundSendResult.Refused(serverErrorReasonKo("mobile_readonly").orEmpty())
        }
        val preview = item.sendPreview
        val previewWire = preview?.wireJson ?: return OutboundSendResult.Refused(PREVIEW_MISSING_KO)
        val endpoint = endpointFor(host) ?: return OutboundSendResult.Refused(HOST_CHANGED_KO)
        val body = OutboundSendWire.requestBody(item, previewWire)
        var lostAnswer = false
        repeat(MAX_CALLS) {
            try {
                val response = api.execute(preview.connectorId, body.toRequestBody(JSON_MEDIA_TYPE), endpoint.binding)
                val result = OutboundSendWire.read(response.code(), (response.body() ?: response.errorBody())?.string())
                return if (lostAnswer && result is OutboundSendResult.Refused) OutboundSendResult.Unanswered else result
            } catch (_: InterruptedIOException) {
                return OutboundSendResult.Unanswered
            } catch (_: IOException) {
                lostAnswer = true
                if (registry.snapshot() !== endpoint) return OutboundSendResult.Unanswered
            }
        }
        return OutboundSendResult.Unanswered
    }

    override suspend fun isApprovedAndUnsent(host: HostProfile, item: BotApprovalItem): Boolean? {
        val endpoint = endpointFor(host) ?: return null
        val body = try {
            api.approvals(endpoint.binding).takeIf { it.isSuccessful }?.body()
        } catch (_: IOException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        } ?: return null
        return OutboundSendMapper.approvedButUnsent(body).any { it.approvalId == item.approvalId }
    }

    private fun endpointFor(host: HostProfile) =
        registry.snapshot()?.takeIf { it.baseUrl == host.baseUrl && hosts.activeProfile.value == host }

    private companion object {
        const val MAX_CALLS = 2
        const val PREVIEW_MISSING_KO = "보낼 내용을 다 받지 못해 보내지 않았어요. 새로 고친 뒤 다시 시도해 주세요."
        const val HOST_CHANGED_KO = "연결한 컴퓨터가 바뀌어 보내지 않았어요."
        val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()
    }
}
