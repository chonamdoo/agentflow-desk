package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.ContextHandoffRequest
import com.agentflow.mobile.core.model.ContextHandoffResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionAgentsPage
import com.agentflow.mobile.core.model.SessionAgentsScope
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionScheduleMutationResult
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot

interface SessionOverviewRepository {
    suspend fun loadOverview(
        host: HostProfile,
        sessionId: String,
        previous: SessionOverviewData? = null,
        includeSchedules: Boolean = true,
    ): Result<SessionOverviewData>

    suspend fun loadSchedules(
        host: HostProfile,
        sessionId: String,
    ): Result<SessionSchedulesSnapshot> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun loadArtifactPreview(
        host: HostProfile,
        artifact: SessionArtifactSummary,
    ): Result<SessionArtifactPreview> =
        Result.failure(UnsupportedOperationException("미리보기를 지원하지 않아요."))

    suspend fun loadArtifactHtmlPreview(
        host: HostProfile,
        artifact: SessionArtifactSummary,
        sessionId: String,
        itemId: String,
    ): Result<ArtifactHtmlPreview> =
        Result.failure(UnsupportedOperationException("HTML 미리 보기를 지원하지 않아요."))

    suspend fun confirmScheduleDraft(
        host: HostProfile,
        sessionId: String,
        draft: SessionScheduleDraft,
    ): Result<SessionScheduleMutationResult> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun cancelScheduleDraft(
        host: HostProfile,
        sessionId: String,
        draft: SessionScheduleDraft,
    ): Result<SessionScheduleMutationResult> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun pauseSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun resumeSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun runScheduleNow(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun deleteSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionScheduleMutationResult> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun loadSessionAgents(
        host: HostProfile,
        sessionId: String,
        scope: SessionAgentsScope = SessionAgentsScope.ACTIVE,
        limit: Int = 50,
        cursor: String? = null,
    ): Result<SessionAgentsPage> =
        Result.failure(UnsupportedOperationException("에이전트 목록을 지원하지 않아요."))

    suspend fun contextHandoff(
        host: HostProfile,
        sessionId: String,
        request: ContextHandoffRequest,
    ): Result<ContextHandoffResult> =
        Result.failure(UnsupportedOperationException("컨텍스트 인계를 지원하지 않아요."))
}
