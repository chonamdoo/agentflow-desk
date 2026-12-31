package com.agentflow.mobile.viewmodel

import com.agentflow.mobile.core.model.SchedulePreviewException
import com.agentflow.mobile.core.model.SchedulePreviewFailureKind
import com.agentflow.mobile.core.model.SchedulePreviewRequest
import com.agentflow.mobile.core.model.SchedulePreviewState
import com.agentflow.mobile.domain.repository.BotOperationsRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

class SchedulePreviewCoordinator(
    private val botOperations: BotOperationsRepository,
    private val scope: CoroutineScope,
    private val onStateChanged: (SchedulePreviewState) -> Unit = {},
) {
    private val mutableState = MutableStateFlow(SchedulePreviewState())
    val state: StateFlow<SchedulePreviewState> = mutableState.asStateFlow()

    private var job: Job? = null
    private var generation: Long = 0L
    private var hostGeneration: Long = 0L
    private var lastRequestKey: String? = null

    private fun publish(next: SchedulePreviewState) {
        mutableState.value = next
        onStateChanged(next)
    }

    fun onHostChanged() {
        hostGeneration += 1L
        clear()
    }

    fun clear() {
        generation += 1L
        job?.cancel()
        job = null
        lastRequestKey = null
        publish(SchedulePreviewState())
    }

    fun request(
        request: SchedulePreviewRequest?,
        forceRetry: Boolean = false,
        debounceMs: Long = 250L,
    ) {
        if (request == null) {
            clear()
            return
        }
        val key = request.cacheKey()
        if (!forceRetry && key == lastRequestKey) {
            return
        }
        val reqGeneration = ++generation
        val reqHostGeneration = hostGeneration
        lastRequestKey = key
        job?.cancel()
        publish(SchedulePreviewState(isLoading = true, requestKey = key))
        job = scope.launch {
            if (debounceMs > 0L) {
                delay(debounceMs)
            }
            if (reqGeneration != generation || reqHostGeneration != hostGeneration || lastRequestKey != key) {
                return@launch
            }
            val result = botOperations.previewSchedule(request)
            if (reqGeneration != generation || reqHostGeneration != hostGeneration || lastRequestKey != key) {
                return@launch
            }
            result
                .onSuccess { preview ->
                    if (reqGeneration != generation || reqHostGeneration != hostGeneration || lastRequestKey != key) {
                        return@onSuccess
                    }
                    publish(
                        SchedulePreviewState(
                            isLoading = false,
                            requestKey = key,
                            timezone = preview.timezone,
                            nextRunsMs = preview.nextRunsMs,
                        ),
                    )
                }
                .onFailure { err ->
                    if (err is CancellationException) throw err
                    if (reqGeneration != generation || reqHostGeneration != hostGeneration || lastRequestKey != key) {
                        return@onFailure
                    }
                    val failureState = when (err) {
                        is SchedulePreviewException -> SchedulePreviewState(
                            isLoading = false,
                            requestKey = key,
                            errorMessage = err.message ?: "다음 3회 미리보기를 불러오지 못했습니다.",
                            isUnsupported = err.kind == SchedulePreviewFailureKind.UNSUPPORTED,
                            isOffline = err.kind == SchedulePreviewFailureKind.OFFLINE,
                            isForbidden = err.kind == SchedulePreviewFailureKind.FORBIDDEN,
                        )
                        is HostNotConnectedException, is IOException -> SchedulePreviewState(
                            isLoading = false,
                            requestKey = key,
                            errorMessage = "오프라인 상태라 다음 3회 미리보기를 확인할 수 없습니다. 연결 후 다시 시도해 주세요.",
                            isOffline = true,
                        )
                        is UnauthorizedSessionException -> SchedulePreviewState(
                            isLoading = false,
                            requestKey = key,
                            errorMessage = "기기 인증이 만료되었습니다. 기기를 다시 연결해 주세요.",
                            isForbidden = true,
                        )
                        is UnsupportedOperationException -> SchedulePreviewState(
                            isLoading = false,
                            requestKey = key,
                            errorMessage = "현재 연결된 서버는 다음 3회 미리보기를 지원하지 않습니다. 서버를 업데이트한 뒤 확인해 주세요.",
                            isUnsupported = true,
                        )
                        else -> SchedulePreviewState(
                            isLoading = false,
                            requestKey = key,
                            errorMessage = err.message ?: "다음 3회 미리보기를 불러오지 못했습니다.",
                        )
                    }
                    publish(failureState)
                }
        }
    }
}
