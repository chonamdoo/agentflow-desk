package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotChatSendResult
import com.agentflow.mobile.core.model.BotChatThread
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BoundedPaging
import com.agentflow.mobile.core.model.McpInstallSummary
import com.agentflow.mobile.core.model.McpPreviewServer
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.EvidenceImage
import com.agentflow.mobile.core.model.GenUiAlreadySubmittedException
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiStatus
import com.agentflow.mobile.core.model.GenUiSubmission
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairedDevice
import com.agentflow.mobile.core.model.VisualEvidence
import com.agentflow.mobile.core.model.runSuspendCatching
import com.agentflow.mobile.core.model.toSessionKey
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.dto.BotChatMessageDto
import com.agentflow.mobile.core.network.dto.BotChatSendRequestDto
import com.agentflow.mobile.core.network.dto.BotGenUiBlocksResponseDto
import com.agentflow.mobile.core.network.dto.BotRunPromptRequestDto
import com.agentflow.mobile.core.network.dto.GenUiSubmitRequestDto
import com.agentflow.mobile.core.network.dto.McpInstallDto
import com.agentflow.mobile.core.network.dto.McpInstallToggleRequestDto
import com.agentflow.mobile.core.network.dto.PushQuietHoursDto
import com.agentflow.mobile.core.network.dto.PushTokenRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.core.model.BiometricSigning
import com.agentflow.mobile.core.network.dto.BiometricKeyRequestDto
import com.agentflow.mobile.domain.mvi.isValidBotStopSegment
import com.agentflow.mobile.domain.repository.AccessForbiddenException
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.BiometricKeyRepository
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.BotChatRepository
import com.agentflow.mobile.domain.repository.DeviceRepository
import com.agentflow.mobile.domain.repository.EvidenceImageRepository
import com.agentflow.mobile.domain.repository.GenUiRepository
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.isForbiddenScopeCode
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import com.agentflow.mobile.domain.usecase.GenUiHold
import com.agentflow.mobile.domain.usecase.GenUiHoldArchive
import com.agentflow.mobile.domain.usecase.GenUiReadReport
import com.agentflow.mobile.domain.usecase.GenUiSubmissionAuthority
import com.agentflow.mobile.domain.usecase.GenUiSubmitOutcome
import com.agentflow.mobile.domain.usecase.GenUiThread
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import com.agentflow.mobile.domain.repository.PushQuietHours
import com.agentflow.mobile.domain.repository.PushRegistrationRepository
import java.security.MessageDigest
import java.util.UUID
import javax.inject.Inject
import javax.inject.Singleton
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import retrofit2.Response

private fun HostConnectionRepository.requireActiveHost() {
    if (activeProfile.value == null) throw HostNotConnectedException()
}

@Singleton
class GenUiRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val registry: ActiveHostRegistry?,
    archive: GenUiHoldArchive?,
) : GenUiRepository {
    constructor(hostRepository: HostConnectionRepository, api: AgentFlowApiService, registry: ActiveHostRegistry? = null) :
        this(hostRepository, api, registry, null)

    private val authority = GenUiSubmissionAuthority(archive)

    override fun threadFor(botId: String): GenUiThread =
        GenUiThread(hostRepository.activeProfile.value?.toSessionKey(), botId)

    override fun currentHold(thread: GenUiThread): GenUiHold = authority.hold(thread)

    override fun observeHold(thread: GenUiThread): Flow<GenUiHold> =
        authority.holds.map { authority.hold(thread) }.distinctUntilChanged()

    override fun holdThread(thread: GenUiThread) = authority.holdThread(thread)

    override fun holdBlock(thread: GenUiThread, blockId: String) = authority.holdBlock(thread, blockId)

    private fun requireHost(thread: GenUiThread): HostProfile =
        hostRepository.activeProfile.value?.takeIf { it.toSessionKey() == thread.host } ?: throw HostNotConnectedException()

    private fun requireBinding(host: HostProfile): HostBinding? {
        val endpoint = (registry ?: return null).snapshot()?.takeIf {
            it.hostId == host.id && it.baseUrl == host.baseUrl && it.pairedAtEpochMs == host.pairedAtEpochMs
        }
        return endpoint?.binding ?: throw HostNotConnectedException()
    }

    override suspend fun loadBlocks(botId: String): Result<List<JsonObject>> = loadBlocks(threadFor(botId))

    override suspend fun loadBlocks(thread: GenUiThread): Result<List<JsonObject>> =
        try {
            val botId = thread.botId
            val binding = requireBinding(requireHost(thread))
            val read = authority.beginRead(thread)
            val response = api.getBotGenUiBlocks(botId, binding)
            val host = requireHost(thread)
            if (response.code() == 401) throw UnauthorizedSessionException()
            if (response.code() == 403) {
                throw SecurityException("권한이 없어 봇 양식을 불러올 수 없습니다 (HTTP 403)")
            }
            if (!response.isSuccessful) {
                throw IllegalStateException("봇 양식 조회 실패 (HTTP ${response.code()})")
            }
            val blocks = response.body()?.blocks.orEmpty().filter { block ->
                val blockBotId = block["botId"]
                blockBotId == null || (A2UiRawJson.hasValidBotId(block) && (blockBotId as? JsonPrimitive)?.content == botId)
            }
            if (!authority.completeRead(read, readReport(host, botId, response, blocks))) {
                throw IllegalStateException("봇 양식의 최신 상태를 아직 확인하지 못했습니다")
            }
            Result.success(blocks)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            Result.failure(e)
        }

    private fun readReport(
        host: HostProfile,
        botId: String,
        response: Response<BotGenUiBlocksResponseDto>,
        shown: List<JsonObject>,
    ): GenUiReadReport {
        val openIds = completeOpenIds(host, botId, response)
        val damaged = response.body()?.blocks.orEmpty().filter(A2UiRawJson::isRejected)
        val damagedIds = damaged.filter { (A2UiRawJson.botId(it) ?: botId) == botId }.map(::exactBlockId)
        return GenUiReadReport(
            openBlockIds = openIds.takeIf { damaged.isEmpty() },
            unverifiedBlockIds = if (MobileScope.isMobileOwner(host.scope)) shownOpenIds(shown) - openIds.orEmpty() else emptySet(),
            damagedBlockIds = damagedIds.filterNotNull().toSet(),
            hasUnknownDamage = null in damagedIds,
        )
    }

    private fun exactBlockId(block: JsonObject): String? =
        (block["blockId"] as? JsonPrimitive)?.takeIf { it.isString && A2UiRawJson.exactId(it.content) == it.content }?.content

    private fun completeOpenIds(host: HostProfile, botId: String, response: Response<BotGenUiBlocksResponseDto>): Set<String>? {
        val expected = host.baseUrl.trim().toHttpUrlOrNull() ?: return null
        val served = response.raw().request.url
        val isSameOrigin = served.scheme == expected.scheme && served.host == expected.host && served.port == expected.port
        if (!isSameOrigin || response.code() != 200) return null
        val blocks = response.body()?.blocks ?: return null
        val byId = blocks.associateBy { block ->
            if (A2UiRawJson.botId(block) != botId) return null
            exactBlockId(block) ?: return null
        }
        if (byId.size != blocks.size) return null
        if (!MobileScope.isMobileOwner(host.scope)) return emptySet()
        return byId.filter { (id, block) -> isOpenCard(id, block) }.keys
    }

    private fun shownOpenIds(blocks: List<JsonObject>): Set<String> =
        GenUiActivityMapper.evaluateStoredBlocks("", blocks)
            .filterIsInstance<GenUiGateResult.Allowed>()
            .filter { it.isOpen }
            .mapTo(mutableSetOf()) { it.blockId }

    private fun isOpenCard(blockId: String, block: JsonObject): Boolean {
        val conversation = block["conversationId"] ?: JsonNull
        val hasUsableConversation = conversation is JsonNull ||
            (conversation is JsonPrimitive && conversation.isString && conversation.content.isNotBlank())
        val isUnsubmitted = listOf("approvalId", "submittedValues").all { (block[it] ?: JsonNull) is JsonNull }
        if (!hasUsableConversation || !isUnsubmitted || block["status"] != JsonPrimitive(GenUiStatus.OPEN)) return false
        val card = GenUiActivityMapper.evaluateStoredBlocks("", listOf(block)).singleOrNull()
        return card is GenUiGateResult.Allowed && card.isOpen && card.blockId == blockId
    }

    override suspend fun submit(botId: String, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
        submit(threadFor(botId), blockId, values)

    override suspend fun submit(thread: GenUiThread, blockId: String, values: Map<String, String>): Result<GenUiSubmission> =
        try {
            val active = requireHost(thread)
            if (!MobileScope.isMobileOwner(active.scope)) {
                throw SecurityException("거부 — 읽기 전용 세션은 폼을 보낼 수 없습니다 (mobile_readonly)")
            }
            val binding = requireBinding(active)
            if (authority.isSubmitted(thread, blockId)) {
                val message = submitFailure(409, ALREADY_SUBMITTED)
                throw GenUiAlreadySubmittedException(blockId, ALREADY_SUBMITTED, message)
            }
            if (!authority.beginSubmit(thread, blockId)) {
                throw IllegalStateException("카드 상태를 확인하는 중이라 보내지 않았습니다. 잠시 후 다시 시도하세요.")
            }
            Result.success(send(thread, blockId, values, binding))
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            Result.failure(e)
        }

    private suspend fun send(
        thread: GenUiThread,
        blockId: String,
        values: Map<String, String>,
        binding: HostBinding?,
    ): GenUiSubmission {
        var outcome = GenUiSubmitOutcome.UNKNOWN
        try {
            val response = api.submitGenUiBlock(thread.botId, blockId, GenUiSubmitRequestDto(values), binding)
            if (response.code() in 400..499) outcome = GenUiSubmitOutcome.REFUSED
            if (response.code() == 401) throw UnauthorizedSessionException()
            val body = response.body()
            val approvalId = body?.approvalId?.trim().orEmpty()
            if (response.isSuccessful && body != null && approvalId.isNotEmpty()) {
                outcome = GenUiSubmitOutcome.SETTLED
                val resolvedBlockId = body.blockId.trim().ifBlank { blockId }
                val resolvedCardId = body.cardId.trim().ifBlank { "apr:$approvalId" }
                return GenUiSubmission(resolvedBlockId, approvalId, resolvedCardId, body.actionClass.trim())
            }
            val error = parseApiError(response.errorBody()?.string())
            val code = error?.code?.trim()?.takeIf { it.isNotEmpty() }
            val message = submitFailure(response.code(), code)
            if (code == ALREADY_SUBMITTED || code == "block_not_open") {
                outcome = GenUiSubmitOutcome.SETTLED
                throw GenUiAlreadySubmittedException(blockId, code, message)
            }
            if (response.code() == 403 || code == "mobile_scope_denied" || code == "mobile_readonly") {
                throw SecurityException(message)
            }
            throw IllegalStateException(message)
        } finally {
            authority.endSubmit(thread, blockId, outcome)
        }
    }

    private fun submitFailure(httpCode: Int, code: String?): String = when (code) {
        "mobile_scope_denied", "mobile_readonly" -> "거부 — 읽기 전용 세션은 폼을 보낼 수 없습니다 ($code)"
        "block_already_submitted", "block_not_open" -> "이미 보낸 폼입니다 ($code)"
        "block_not_found" -> "이 폼은 더 이상 열려 있지 않습니다 ($code)"
        "block_not_form" -> "보낼 수 있는 폼이 아닙니다 ($code)"
        "bot_not_active" -> "봇이 활성 상태가 아니라 보낼 수 없습니다 ($code)"
        "run_bot_mismatch" -> "실행 대상 봇과 일치하지 않아 보낼 수 없습니다 ($code)"
        "invalid_values", "invalid_genui_submit" -> "입력값을 확인하세요 ($code)"
        "invalid_datetime" -> mapInvalidDateTimeError(code) ?: "날짜 또는 시각이 올바르지 않습니다 ($code)"
        "E_ESTOP", "estop_active" -> "전체 봇 멈춤 중이라 보낼 수 없습니다 ($code)"
        else -> when {
            httpCode == 403 -> "거부 — 읽기 전용 세션은 폼을 보낼 수 없습니다 (HTTP 403)"
            code != null -> "보내지 못했습니다 (HTTP $httpCode · $code)"
            else -> "보내지 못했습니다 (HTTP $httpCode)"
        }
    }

    private companion object {
        const val ALREADY_SUBMITTED = "block_already_submitted"
    }
}

@Singleton
class DeviceRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : DeviceRepository {

    override suspend fun load(): Result<DeviceOverview> = runSuspendCatching {
        hostRepository.requireActiveHost()
        val response = api.getMobileDevices()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            throw IllegalStateException("기기 목록 조회 실패 (HTTP ${response.code()})")
        }
        DeviceOverview(
            devices = body.devices.map {
                PairedDevice(
                    id = it.id,
                    label = it.label.ifBlank { it.id },
                    scope = it.scope,
                    lastSeenEpochMs = DeskMappers.parseInstantMs(it.lastSeenAt) ?: 0L,
                    isCurrent = it.isCurrent,
                    biometricKeyRegistered = it.biometricKeyRegistered,
                )
            },
            apnsEnabled = body.push.apns,
            fcmEnabled = body.push.fcm,
        )
    }

    override suspend fun revokeCurrent(): Result<Unit> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        val response = api.revokeCurrentDevice()
        if (response.code() != 401 && (!response.isSuccessful || response.body()?.revoked != true)) {
            val code = parseApiError(response.errorBody()?.string())?.code
            throw IllegalStateException("연결 해제 요청 실패 (HTTP ${response.code()}${code?.let { " · $it" }.orEmpty()})")
        }
        hostRepository.removeProfile(active.id)
    }
}

@Singleton
class PushRegistrationRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val registry: ActiveHostRegistry?,
) : PushRegistrationRepository {
    constructor(hostRepository: HostConnectionRepository, api: AgentFlowApiService) :
        this(hostRepository, api, null)

    private fun requireBinding(): HostBinding? {
        val host = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        val reg = registry ?: return null
        val endpoint = reg.snapshot()?.takeIf {
            it.hostId == host.id && it.baseUrl == host.baseUrl && it.pairedAtEpochMs == host.pairedAtEpochMs
        }
        return endpoint?.binding ?: throw HostNotConnectedException()
    }

    override suspend fun registerFcmToken(
        token: String,
        quietHours: PushQuietHours?,
    ): Result<Boolean> = runSuspendCatching {
        val binding = requireBinding()
        val response = api.registerPushToken(
            PushTokenRequestDto(
                platform = "fcm",
                token = token,
                quietHours = quietHours?.let {
                    PushQuietHoursDto(
                        enabled = it.enabled,
                        start = it.start,
                        end = it.end,
                        timezone = it.timezone,
                    )
                },
            ),
            binding,
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        val body = response.body()
        if (!response.isSuccessful || body?.registered != true) {
            throw IllegalStateException("푸시 토큰 등록 실패 (HTTP ${response.code()})")
        }
        body.serverPushEnabled
    }

    override suspend fun remove(): Result<Unit> = runSuspendCatching {
        val binding = requireBinding()
        val response = api.removePushToken(binding)
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (!response.isSuccessful) throw IllegalStateException("푸시 토큰 삭제 실패 (HTTP ${response.code()})")
    }
}

@Singleton
class EvidenceImageRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
) : EvidenceImageRepository {

    override suspend fun load(visual: VisualEvidence): Result<EvidenceImage> = runSuspendCatching {
        hostRepository.requireActiveHost()
        val response = api.getQaEvidenceImage(visual.evidenceId, visual.artifactId)
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val code = parseApiError(response.errorBody()?.string())?.code
            throw IllegalStateException(
                when (code) {
                    "artifact_unverified" -> "서버가 파일을 검증하지 못했습니다 ($code)"
                    "artifact_root_unavailable" -> "서버에 증거 저장소가 없습니다 ($code)"
                    "evidence_not_found", "image_not_found" -> "증거 이미지를 찾을 수 없습니다 ($code)"
                    else -> "이미지를 불러오지 못했습니다 (HTTP ${response.code()}${code?.let { " · $it" }.orEmpty()})"
                },
            )
        }
        val bytes = body.bytes()
        val actual = sha256Hex(bytes)
        val mime = response.headers()["Content-Type"]?.substringBefore(';')?.trim().orEmpty().ifBlank { "image/*" }
        EvidenceImage(bytes, mime, actual, matchesRecorded = actual.equals(visual.sha256.trim(), ignoreCase = true))
    }

    private fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}

@Singleton
class BiometricKeyRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val keys: BiometricKeyProvider,
    private val signer: BiometricSigner,
) : BiometricKeyRepository {

    override suspend fun register(): Result<Unit> = runSuspendCatching {
        hostRepository.requireActiveHost()
        val publicKey = keys.publicKeyBase64()
            ?: throw IllegalStateException("이 기기에 지문이 등록돼 있지 않아 키를 만들 수 없습니다. 설정 앱에서 지문을 등록하세요")
        // One prompt proves the key works before the host is asked to trust it.
        signer.sign(BiometricSignRequest("지문 인증", "이 기기를 승인 키로 등록합니다", BiometricSigning.REGISTRATION_PROOF_PAYLOAD)).getOrThrow()
        val response = api.registerBiometricKey(BiometricKeyRequestDto(publicKey))
        if (!response.isSuccessful) {
            val code = parseApiError(response.errorBody()?.string())?.code
            throw IllegalStateException(
                when (code) {
                    "biometric_key_exists" -> "이 기기에는 이미 키가 등록돼 있습니다. 서명이 거부되면 데스크톱에서 다시 페어링하세요 ($code)"
                    "mobile_scope_denied", "mobile_readonly" -> "거부 — 이 세션 권한으로는 키를 등록할 수 없습니다 ($code)"
                    else -> "지문 인증 키 등록 실패 (HTTP ${response.code()}${code?.let { " · $it" }.orEmpty()})"
                },
            )
        }
    }
}

@Singleton
class BotChatRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: AgentFlowApiService,
    private val registry: ActiveHostRegistry?,
) : BotChatRepository {

    constructor(
        hostRepository: HostConnectionRepository,
        api: AgentFlowApiService,
    ) : this(hostRepository, api, null)

    private fun matchingBinding(host: HostProfile): HostBinding {
        val endpoint = (registry ?: throw HostNotConnectedException()).snapshot()?.takeIf {
            it.hostId == host.id && it.baseUrl == host.baseUrl && it.pairedAtEpochMs == host.pairedAtEpochMs
        }
        return endpoint?.binding ?: throw HostNotConnectedException()
    }

    override suspend fun stopConversation(
        botId: String,
        conversationId: String,
    ): Result<Unit> = try {
        val host = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (!MobileScope.isMobileOwner(host.scope)) {
            throw SecurityException("거부 — 보기만 권한으로는 답변을 멈출 수 없습니다 (mobile_forbidden)")
        }
        require(isValidBotStopSegment(botId)) { "유효한 봇 식별자가 필요합니다" }
        require(isValidBotStopSegment(conversationId)) { "유효한 대화 식별자가 필요합니다" }
        val binding = matchingBinding(host)
        val response = api.stopBotConversation(
            botId = botId,
            conversationId = conversationId,
            binding = binding,
        )
        if (response.code() == 401) throw UnauthorizedSessionException()
        if (response.code() == 403) {
            val error = parseApiError(response.errorBody()?.string())
            throw SecurityException(stopFailure(response.code(), error?.code, error?.message))
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val error = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(stopFailure(response.code(), error?.code, error?.message))
        }
        if (!body.ok || body.botId != botId || body.conversationId != conversationId) {
            throw IllegalStateException("답변 중지 응답이 현재 대화와 일치하지 않습니다")
        }
        val postHost = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (postHost.id != host.id ||
            postHost.baseUrl != host.baseUrl ||
            postHost.pairedAtEpochMs != host.pairedAtEpochMs ||
            !MobileScope.isMobileOwner(postHost.scope)
        ) {
            throw HostNotConnectedException()
        }
        val postBinding = matchingBinding(postHost)
        if (postBinding !== binding) {
            throw HostNotConnectedException()
        }
        Result.success(Unit)
    } catch (e: CancellationException) {
        throw e
    } catch (e: Throwable) {
        Result.failure(e)
    }

    override suspend fun loadModels(botId: String) = runSuspendCatching {
        hostRepository.requireActiveHost()
        api.getBotChatModels(botId).chatModels()
    }

    override suspend fun loadMessages(botId: String, conversationId: String?): Result<BotChatThread> =
        runSuspendCatching {
            hostRepository.requireActiveHost()
            val response = api.getBotMessages(
                botId = botId,
                conversationId = conversationId,
                limit = BoundedPaging.clampLimit(BoundedPaging.DEFAULT_MESSAGE_LIMIT),
            )
            if (response.code() == 404) {
                return@runSuspendCatching BotChatThread(conversationId = conversationId, messages = emptyList())
            }
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                val error = parseApiError(response.errorBody()?.string())
                val message = chatFailure(response.code(), error?.code, error?.message)
                if (response.code() == 403 || isForbiddenScopeCode(error?.code)) {
                    throw AccessForbiddenException(
                        httpStatus = response.code(),
                        errorCode = error?.code,
                        message = message,
                    )
                }
                throw IllegalStateException(message)
            }
            val responseConversationId = body.conversationId?.trim()?.takeIf { it.isNotEmpty() }
            BotChatThread(
                conversationId = responseConversationId,
                messages = body.messages.map { dto -> mapMessage(dto, responseConversationId) },
            )
        }

    override suspend fun sendMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        selection: ChatModelOption?,
    ): Result<BotChatSendResult> = sendMessage(botId, prompt, conversationId, selection, emptyList(), null)

    override suspend fun sendMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
    ): Result<BotChatSendResult> = sendMessage(botId, prompt, conversationId, selection, attachments, null)

    override suspend fun sendMessage(
        botId: String,
        prompt: String,
        conversationId: String?,
        selection: ChatModelOption?,
        attachments: List<com.agentflow.mobile.core.model.ChatAttachmentDraft>,
        deepDrill: Boolean?,
    ): Result<BotChatSendResult> = runSuspendCatching {
        hostRepository.requireActiveHost()
        val trimmed = prompt.trim()
        require(trimmed.isNotEmpty() || attachments.isNotEmpty()) { "보낼 메시지나 첨부 파일을 입력하세요" }

        val clientMessageId = "mob-${UUID.randomUUID()}"
        val response = api.sendBotMessage(
            botId = botId,
            request = BotChatSendRequestDto(
                prompt = trimmed,
                content = trimmed,
                conversationId = conversationId,
                clientMessageId = clientMessageId,
                modelSelection = selection?.toSelectionDto(),
                attachments = attachments
                    .takeIf { it.isNotEmpty() }
                    ?.map {
                        com.agentflow.mobile.core.network.dto.ChatAttachmentUploadDto(
                            name = it.name,
                            mimeType = it.mimeType,
                            dataBase64 = it.dataBase64,
                        )
                    },
                deepDrill = deepDrill,
            ),
        )
        if (selection == null && attachments.isEmpty() && (response.code() == 404 || response.code() == 405)) {
            return@runSuspendCatching sendViaRunsFallback(botId, trimmed, conversationId, clientMessageId)
        }
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val error = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(chatFailure(response.code(), error?.code, error?.message))
        }
        val resolvedConversationId = body.conversationId.trim()
            .ifEmpty { conversationId?.trim().orEmpty() }
            .takeIf { it.isNotEmpty() }
        val userMsg = body.userMessage?.let { mapMessage(it, resolvedConversationId) }
        val assistantMsg = body.assistantMessage?.let { mapMessage(it, resolvedConversationId) }
        BotChatSendResult(
            conversationId = resolvedConversationId,
            userMessage = userMsg,
            assistantMessage = assistantMsg,
            linkedRunId = assistantMsg?.linkedRunId ?: userMsg?.linkedRunId,
            hasPendingApproval = body.pendingApproval != null || body.pendingApprovals.isNotEmpty(),
        )
    }

    private suspend fun sendViaRunsFallback(
        botId: String,
        prompt: String,
        conversationId: String?,
        clientMessageId: String,
    ): BotChatSendResult {
        val runResponse = api.startBotRun(botId = botId, request = BotRunPromptRequestDto(prompt = prompt))
        val runBody = runResponse.body()
        val runId = runBody?.resolvedRunId
        if (!runResponse.isSuccessful || runId == null) {
            val error = parseApiError(runResponse.errorBody()?.string())
            throw IllegalStateException(chatFailure(runResponse.code(), error?.code, error?.message))
        }
        val nowMs = System.currentTimeMillis()
        val userMsg = BotChatMessage(
            messageId = clientMessageId,
            conversationId = conversationId.orEmpty(),
            seq = Int.MAX_VALUE,
            role = BotChatRole.USER,
            content = prompt,
            linkedRunId = runId,
            createdAtEpochMs = nowMs,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        return BotChatSendResult(
            conversationId = conversationId,
            userMessage = userMsg,
            assistantMessage = null,
            linkedRunId = runId,
            hasPendingApproval = false,
        )
    }

    private fun mapMessage(
        dto: BotChatMessageDto,
        fallbackConversationId: String? = null,
    ): BotChatMessage = DeskMappers.mapBotChatMessage(dto, fallbackConversationId)

    private fun chatFailure(httpCode: Int, code: String?, serverMessage: String?): String = when (code) {
        "mobile_scope_denied", "mobile_readonly", "mobile_forbidden" -> "거부 — 보기만 권한으로는 변경할 수 없습니다"
        "E_ESTOP" -> "전체 봇 멈춤 중이라 메시지를 보낼 수 없습니다"
        "bot_not_found" -> "이 봇을 찾을 수 없습니다"
        "invalid_datetime" -> mapInvalidDateTimeError(code) ?: "날짜 또는 시각이 올바르지 않습니다"
        else -> serverMessage?.takeIf { it.isNotBlank() }
            ?: if (code != null) "메시지를 보내지 못했습니다 (HTTP $httpCode · $code)" else "메시지를 보내지 못했습니다 (HTTP $httpCode)"
    }

    private fun stopFailure(httpCode: Int, code: String?, serverMessage: String?): String = when (code) {
        "mobile_scope_denied", "mobile_readonly", "mobile_forbidden" -> "거부 — 보기만 권한으로는 변경할 수 없습니다"
        "E_ESTOP" -> "전체 봇 멈춤 중이라 답변을 멈출 수 없습니다"
        "bot_not_found" -> "이 봇을 찾을 수 없습니다"
        "conversation_not_found" -> "이 대화를 찾을 수 없습니다"
        else -> serverMessage?.takeIf { it.isNotBlank() }
            ?: if (code != null) "답변 중지 요청에 실패했습니다 (HTTP $httpCode · $code)" else "답변 중지 요청에 실패했습니다 (HTTP $httpCode)"
    }

    override suspend fun loadMcpPreview(projectId: String?, botId: String?): Result<List<McpPreviewServer>> =
        runSuspendCatching {
            hostRepository.requireActiveHost()
            val response = api.getMcpPreview(
                projectId = projectId?.takeIf { it.isNotBlank() },
                botId = botId?.takeIf { it.isNotBlank() },
            )
            if (response.code() == 401) throw com.agentflow.mobile.domain.repository.UnauthorizedSessionException()
            if (response.code() == 404 || response.code() == 405) {
                return@runSuspendCatching emptyList()
            }
            val body = response.body()
            if (!response.isSuccessful || body == null) {
                val error = parseApiError(response.errorBody()?.string())
                throw IllegalStateException(
                    error?.message?.takeIf { it.isNotBlank() }
                        ?: "MCP 미리보기를 불러오지 못했습니다 (HTTP ${response.code()})",
                )
            }
            body.servers.map(DeskMappers::mapMcpPreviewServer)
        }

    override suspend fun loadMcpInstalls(): Result<List<McpInstallSummary>> = runSuspendCatching {
        hostRepository.requireActiveHost()
        val response = api.getMcpInstalls()
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val error = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(
                error?.message?.takeIf { it.isNotBlank() }
                    ?: "MCP 목록을 불러오지 못했습니다 (HTTP ${response.code()})",
            )
        }
        body.installs.map(::mapMcpInstall)
    }

    override suspend fun toggleBotMcpInstall(
        installId: String,
        botId: String,
        enabled: Boolean,
    ): Result<McpInstallSummary> = runSuspendCatching {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (active.scope == "mobile:readonly") {
            throw IllegalStateException("읽기 전용 기기에서는 MCP 연결을 바꿀 수 없습니다 (mobile_forbidden)")
        }
        val response = api.toggleMcpInstall(
            installId = installId,
            request = McpInstallToggleRequestDto(enabled = enabled, botId = botId),
        )
        val body = response.body()
        if (!response.isSuccessful || body == null) {
            val error = parseApiError(response.errorBody()?.string())
            throw IllegalStateException(chatFailure(response.code(), error?.code, error?.message))
        }
        mapMcpInstall(body.install)
    }

    private fun mapMcpInstall(dto: McpInstallDto): McpInstallSummary = McpInstallSummary(
        installId = dto.installId,
        titleKo = dto.titleKo.ifBlank { dto.name.ifBlank { dto.installId } },
        transport = dto.transport,
        riskTier = dto.riskTier,
        pinnedVersion = dto.pinnedVersion,
        enabled = dto.enabled,
        targetBotIds = dto.targetBotIds,
        lastTestOk = dto.lastTestOk,
        lastToolCount = dto.lastToolCount,
        authKind = dto.authKind,
    )
}
