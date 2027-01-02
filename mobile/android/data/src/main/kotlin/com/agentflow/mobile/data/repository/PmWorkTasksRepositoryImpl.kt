package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.EnsureProjectPmResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PmTeamContinueReceipt
import com.agentflow.mobile.core.model.PmWorkTasksException
import com.agentflow.mobile.core.model.WORK_TASK_REQUEST_PREFIX
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskAnswerReceipt
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskListSnapshot
import com.agentflow.mobile.core.model.pmWorkTasksErrorMessageKo
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.api.PmWorkTasksApi
import com.agentflow.mobile.core.network.dto.SessionApprovalDecisionDto
import com.agentflow.mobile.core.network.dto.SessionApprovalResponseRequestDto
import com.agentflow.mobile.core.network.dto.SessionQuestionAnswerDto
import com.agentflow.mobile.core.network.dto.SessionQuestionResponseRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostEndpoint
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.PmWorkTasksMapper
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.PmWorkTasksRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import retrofit2.Response

@Singleton
class PmWorkTasksRepositoryImpl @Inject constructor(
    private val hostRepository: HostConnectionRepository,
    private val api: PmWorkTasksApi,
    private val botParityApi: BotParityApi,
    private val registry: ActiveHostRegistry,
    private val sessionExpiry: SessionExpiry,
) : PmWorkTasksRepository {

    private data class BoundHost(
        val profile: HostProfile,
        val endpoint: ActiveHostEndpoint,
    ) {
        val binding: HostBinding
            get() = endpoint.binding
    }

    override suspend fun ensureProjectPm(projectId: String): Result<EnsureProjectPmResult> =
        runCatchingSuspend {
            val cleanProjectId = requireCleanId(projectId, "project_id")
            val bound = activeHostBinding(requireWritable = true)
            val body = unwrapResponse(
                bound = bound,
                response = api.ensureProjectPm(
                    projectId = cleanProjectId,
                    binding = bound.binding,
                ),
            )
            val sessionDto = body.session
                ?: throw PmWorkTasksException(
                    httpStatus = 502,
                    errorCode = "invalid_response",
                    message = "PM 대화 응답에 session 정보가 없습니다.",
                )
            EnsureProjectPmResult(
                session = DeskMappers.mapProjectSession(sessionDto),
                seq = body.seq,
                archivedSessionId = body.archivedSessionId?.takeIf { it.isNotBlank() },
            )
        }

    override suspend fun listWorkTasks(sessionId: String): Result<WorkTaskListSnapshot> =
        runCatchingSuspend {
            val cleanSessionId = requireCleanId(sessionId, "session_id")
            val bound = activeHostBinding(requireWritable = false)
            val body = unwrapResponse(
                bound = bound,
                response = api.listWorkTasks(
                    sessionId = cleanSessionId,
                    binding = bound.binding,
                ),
            )
            PmWorkTasksMapper.mapList(body)
        }

    override suspend fun getWorkTask(
        sessionId: String,
        taskId: String,
    ): Result<WorkTaskDetailSnapshot> = runCatchingSuspend {
        val cleanSessionId = requireCleanId(sessionId, "session_id")
        val cleanTaskId = requireCleanId(taskId, "task_id")
        val bound = activeHostBinding(requireWritable = false)
        val body = unwrapResponse(
            bound = bound,
            response = api.getWorkTask(
                sessionId = cleanSessionId,
                taskId = cleanTaskId,
                binding = bound.binding,
            ),
        )
        runCatching { PmWorkTasksMapper.mapDetail(body) }.getOrElse {
            throw PmWorkTasksException(
                httpStatus = 502,
                errorCode = "invalid_response",
                message = "작업 상세 응답에 task 정보가 없습니다.",
            )
        }
    }

    override suspend fun pauseWorkTask(
        sessionId: String,
        taskId: String,
    ): Result<WorkTaskItem> = mutatePause(sessionId = sessionId, taskId = taskId, pause = true)

    override suspend fun resumeWorkTask(
        sessionId: String,
        taskId: String,
    ): Result<WorkTaskItem> = mutatePause(sessionId = sessionId, taskId = taskId, pause = false)

    override suspend fun continuePmTeam(
        sessionId: String,
    ): Result<PmTeamContinueReceipt> = runCatchingSuspend {
        val cleanSessionId = requireCleanId(sessionId, "session_id")
        val bound = activeHostBinding(requireWritable = true)
        val body = unwrapResponse(
            bound = bound,
            response = api.continuePmTeam(
                sessionId = cleanSessionId,
                binding = bound.binding,
            ),
        )
        PmTeamContinueReceipt(
            sessionId = body.sessionId.ifBlank { cleanSessionId },
            turnId = body.turnId?.takeIf { it.isNotBlank() },
            alreadyQueued = body.alreadyQueued,
        )
    }

    override suspend fun answerWorkRequest(
        sessionId: String,
        requestId: String,
        answer: WorkTaskAnswer,
    ): Result<WorkTaskAnswerReceipt> = runCatchingSuspend {
        val cleanSessionId = requireCleanId(sessionId, "session_id")
        val cleanRequestId = requireCleanId(requestId, "request_id")
        if (!cleanRequestId.startsWith(WORK_TASK_REQUEST_PREFIX)) {
            throw PmWorkTasksException(
                httpStatus = 400,
                errorCode = "invalid_request",
                message = "작업 요청 식별자는 wreq-로 시작해야 합니다.",
            )
        }
        val bound = activeHostBinding(requireWritable = true)
        val response = when (answer) {
            is WorkTaskAnswer.SelectChoice -> {
                val optionId = requireNonBlankText(answer.optionId, "invalid_question_answer", "선택할 항목을 골라 주세요.")
                botParityApi.respondToQuestion(
                    host = bound.binding,
                    sessionId = cleanSessionId,
                    request = SessionQuestionResponseRequestDto(
                        requestId = cleanRequestId,
                        response = SessionQuestionAnswerDto(
                            kind = "answer",
                            answers = mapOf("choice" to listOf(optionId)),
                        ),
                    ),
                )
            }

            is WorkTaskAnswer.RequestChoiceRevision -> {
                val feedback = requireNonBlankText(answer.feedback, "invalid_question_answer", "고칠 점을 입력해 주세요.")
                botParityApi.respondToQuestion(
                    host = bound.binding,
                    sessionId = cleanSessionId,
                    request = SessionQuestionResponseRequestDto(
                        requestId = cleanRequestId,
                        response = SessionQuestionAnswerDto(
                            kind = "answer",
                            answers = mapOf("feedback" to listOf(feedback)),
                        ),
                    ),
                )
            }

            is WorkTaskAnswer.AnswerQuestion -> {
                val text = requireNonBlankText(answer.text, "invalid_question_answer", "답변을 입력해 주세요.")
                botParityApi.respondToQuestion(
                    host = bound.binding,
                    sessionId = cleanSessionId,
                    request = SessionQuestionResponseRequestDto(
                        requestId = cleanRequestId,
                        response = SessionQuestionAnswerDto(
                            kind = "answer",
                            answers = mapOf("answer" to listOf(text)),
                        ),
                    ),
                )
            }

            WorkTaskAnswer.Approve -> botParityApi.respondToApproval(
                host = bound.binding,
                sessionId = cleanSessionId,
                request = SessionApprovalResponseRequestDto(
                    requestId = cleanRequestId,
                    response = SessionApprovalDecisionDto(
                        kind = "approval",
                        decision = "allow_once",
                    ),
                ),
            )

            is WorkTaskAnswer.Deny -> botParityApi.respondToApproval(
                host = bound.binding,
                sessionId = cleanSessionId,
                request = SessionApprovalResponseRequestDto(
                    requestId = cleanRequestId,
                    response = SessionApprovalDecisionDto(
                        kind = "approval",
                        decision = "deny",
                        message = answer.message?.trim()?.takeIf { it.isNotEmpty() },
                    ),
                ),
            )

            is WorkTaskAnswer.ConfirmSendCheck -> botParityApi.respondToQuestion(
                host = bound.binding,
                sessionId = cleanSessionId,
                request = SessionQuestionResponseRequestDto(
                    requestId = cleanRequestId,
                    response = SessionQuestionAnswerDto(
                        kind = "answer",
                        answers = mapOf("choice" to listOf(if (answer.sent) "sent" else "not_sent")),
                    ),
                ),
            )
        }
        val receipt = unwrapResponse(bound = bound, response = response)
        if (receipt.ok != true || receipt.requestId != cleanRequestId) {
            throw PmWorkTasksException(
                httpStatus = 502,
                errorCode = "invalid_response",
                message = "답변 결과를 확인할 수 없습니다. 다시 불러오세요.",
            )
        }
        WorkTaskAnswerReceipt(
            requestId = cleanRequestId,
            idempotentReplay = receipt.idempotentReplay == true,
        )
    }

    private suspend fun mutatePause(
        sessionId: String,
        taskId: String,
        pause: Boolean,
    ): Result<WorkTaskItem> = runCatchingSuspend {
        val cleanSessionId = requireCleanId(sessionId, "session_id")
        val cleanTaskId = requireCleanId(taskId, "task_id")
        val bound = activeHostBinding(requireWritable = true)
        val response = if (pause) {
            api.pauseWorkTask(sessionId = cleanSessionId, taskId = cleanTaskId, binding = bound.binding)
        } else {
            api.resumeWorkTask(sessionId = cleanSessionId, taskId = cleanTaskId, binding = bound.binding)
        }
        val body = unwrapResponse(bound = bound, response = response)
        val taskDto = body.task
            ?: throw PmWorkTasksException(
                httpStatus = 502,
                errorCode = "invalid_response",
                message = "작업 변경 응답에 task 정보가 없습니다.",
            )
        PmWorkTasksMapper.mapTask(taskDto)
    }

    private fun requireCleanId(raw: String, field: String): String {
        val clean = raw.trim()
        if (clean.isEmpty() ||
            clean != raw ||
            clean.contains('/') ||
            clean.contains('\\') ||
            clean.contains("..") ||
            clean.any { it.isISOControl() }
        ) {
            throw PmWorkTasksException(
                httpStatus = 400,
                errorCode = "invalid_$field",
                message = "유효하지 않은 식별자입니다.",
            )
        }
        return clean
    }

    private fun requireNonBlankText(raw: String, code: String, message: String): String {
        val clean = raw.trim()
        if (clean.isEmpty()) {
            throw PmWorkTasksException(
                httpStatus = 400,
                errorCode = code,
                message = message,
            )
        }
        return clean
    }

    private fun activeHostBinding(requireWritable: Boolean): BoundHost {
        val active = hostRepository.activeProfile.value ?: throw HostNotConnectedException()
        if (sessionExpiry.isExpired(active)) {
            throw UnauthorizedSessionException()
        }
        val endpoint = registry.snapshot()
        val matchesHost = endpoint != null &&
            endpoint.baseUrl == active.baseUrl &&
            (endpoint.hostId == null || endpoint.hostId == active.id) &&
            (endpoint.pairedAtEpochMs == 0L || endpoint.pairedAtEpochMs == active.pairedAtEpochMs)
        if (!matchesHost) {
            throw HostNotConnectedException()
        }
        if (endpoint.isRevoked) {
            sessionExpiry.expire(active)
            throw UnauthorizedSessionException()
        }
        if (requireWritable && !MobileScope.isMobileOwner(active.scope)) {
            throw PmWorkTasksException(
                httpStatus = 403,
                errorCode = "readonly_forbidden",
                message = pmWorkTasksErrorMessageKo(403, "readonly_forbidden", null),
            )
        }
        return BoundHost(active, endpoint)
    }

    private fun isStillBound(bound: BoundHost): Boolean {
        val currentProfile = hostRepository.activeProfile.value ?: return false
        val currentEndpoint = registry.snapshot() ?: return false
        return currentEndpoint === bound.endpoint &&
            currentProfile == bound.profile &&
            !currentEndpoint.isRevoked
    }

    private fun <T> unwrapResponse(bound: BoundHost, response: Response<T>): T {
        val code = response.code()
        if (code == 401) {
            val currentProfile = hostRepository.activeProfile.value
            val currentEndpoint = registry.snapshot()
            if (currentEndpoint === bound.endpoint && currentProfile == bound.profile) {
                sessionExpiry.expire(bound.profile)
                throw UnauthorizedSessionException()
            }
            throw IOException(DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE)
        }
        if (!isStillBound(bound)) {
            throw IOException(DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE)
        }
        val body = response.body()
        if (response.isSuccessful && body != null) return body
        val rawErr = response.errorBody()?.string()
        val parsed = parseApiError(rawErr)
        val errorCode = parsed?.code
        throw PmWorkTasksException(
            httpStatus = code,
            errorCode = errorCode,
            message = pmWorkTasksErrorMessageKo(
                httpStatus = code,
                errorCode = errorCode,
                fallbackMessage = parsed?.message,
            ),
        )
    }

    private suspend fun <T> runCatchingSuspend(block: suspend () -> T): Result<T> =
        try {
            Result.success(block())
        } catch (ce: CancellationException) {
            throw ce
        } catch (t: Throwable) {
            Result.failure(t)
        }
}
