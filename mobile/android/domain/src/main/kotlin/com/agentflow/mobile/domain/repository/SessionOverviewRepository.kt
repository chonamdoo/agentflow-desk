package com.agentflow.mobile.domain.repository

import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactPreview
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.SessionScheduleDraft
import com.agentflow.mobile.core.model.SessionScheduleItem
import com.agentflow.mobile.core.model.SessionSchedulesSnapshot

interface SessionOverviewRepository {
    suspend fun loadOverview(
        host: HostProfile,
        sessionId: String,
        previous: SessionOverviewData? = null,
    ): Result<SessionOverviewData>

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
    ): Result<SessionSchedulesSnapshot> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun cancelScheduleDraft(
        host: HostProfile,
        sessionId: String,
        draft: SessionScheduleDraft,
    ): Result<SessionSchedulesSnapshot> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun pauseSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionSchedulesSnapshot> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun resumeSchedule(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionSchedulesSnapshot> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))

    suspend fun runScheduleNow(
        host: HostProfile,
        sessionId: String,
        schedule: SessionScheduleItem,
    ): Result<SessionSchedulesSnapshot> =
        Result.failure(UnsupportedOperationException("스레드 자동화를 지원하지 않아요."))
}
