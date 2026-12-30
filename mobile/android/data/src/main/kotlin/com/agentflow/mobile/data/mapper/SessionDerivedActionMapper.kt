package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionCheckpoint
import com.agentflow.mobile.core.model.SessionDerivedCapabilities
import com.agentflow.mobile.core.model.SessionDerivedContext
import com.agentflow.mobile.core.model.SessionPromoteOutcome
import com.agentflow.mobile.core.model.SessionPromoteTarget
import com.agentflow.mobile.core.model.SessionRestoreOutcome
import com.agentflow.mobile.core.network.api.SessionCheckpointDto
import com.agentflow.mobile.core.network.api.SessionPromoteResponseDto
import com.agentflow.mobile.core.network.api.SessionRestoreResponseDto
import com.agentflow.mobile.core.network.dto.AfStateDto
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto

object SessionDerivedActionMapper {
    fun mapCapabilities(capabilities: CapabilitiesSnapshotDto?): SessionDerivedCapabilities {
        val items = capabilities?.takeIf { it.schema == SessionDerivedCapabilities.SCHEMA_VERSION }?.items
            ?: return SessionDerivedCapabilities()
        return SessionDerivedCapabilities(
            supportsCheckpoints = items[SessionDerivedCapabilities.CAPABILITY_CHECKPOINTS]?.state == "available",
            supportsPromote = items[SessionDerivedCapabilities.CAPABILITY_PROMOTE]?.state == "available",
        )
    }

    fun mapEverydaySessions(
        sessions: List<SessionDto>,
        af: AfStateDto? = null,
    ): List<ProjectSessionSummary> {
        val afRunCardStates = DeskMappers.mapAfRunCardStates(af)
        return sessions.mapNotNull { dto ->
            val archived = dto.archivedAt?.trim().orEmpty()
            val projectId = dto.projectId?.trim().orEmpty()
            val afRun = (dto.afRun ?: dto.afRunCamel)?.trim().orEmpty()
            val role = dto.role?.trim().orEmpty()
            if (archived.isNotEmpty() ||
                dto.status.trim().equals("archived", ignoreCase = true) ||
                projectId.isNotEmpty() ||
                dto.id.startsWith("af:") ||
                afRun.isNotEmpty() ||
                (role.isNotEmpty() && !role.equals("agent", ignoreCase = true)) ||
                dto.purpose.equals(com.agentflow.mobile.core.model.WORK_TASK_SESSION_PURPOSE, ignoreCase = true) ||
                dto.forkedFrom?.kind.equals("side_chat", ignoreCase = true)
            ) {
                return@mapNotNull null
            }
            val mapped = DeskMappers.mapProjectSession(dto, afRunCardStates = afRunCardStates)
            mapped.takeIf { it.isEverydayMode }
        }.sortedWith(
            compareByDescending<ProjectSessionSummary> { it.updatedAtEpochMs }
                .thenBy { it.sessionId },
        )
    }

    fun mapContext(snapshot: SnapshotResponseDto): SessionDerivedContext = SessionDerivedContext(
        capabilities = mapCapabilities(snapshot.capabilities),
        everydaySessions = mapEverydaySessions(snapshot.sessions, snapshot.af),
    )

    fun mapCheckpoints(
        expectedSessionId: String,
        items: List<SessionCheckpointDto>,
    ): List<SessionCheckpoint> = items.mapNotNull { dto ->
        val rawOwner = dto.sessionId.trim()
        if (rawOwner.isNotEmpty() && rawOwner != expectedSessionId) return@mapNotNull null
        if (dto.index < 0 || dto.commit.isBlank()) return@mapNotNull null
        SessionCheckpoint(
            sessionId = expectedSessionId,
            index = dto.index,
            ref = dto.ref,
            commit = dto.commit,
            turnId = dto.turnId?.trim()?.takeIf { it.isNotEmpty() },
            createdAt = dto.createdAt?.trim()?.takeIf { it.isNotEmpty() },
        )
    }.sortedBy { it.index }

    fun mapRestoreOutcome(dto: SessionRestoreResponseDto): SessionRestoreOutcome = SessionRestoreOutcome(
        index = dto.index,
        restored = dto.restored,
        deleted = dto.deleted,
        lessonCaptureFailed = dto.lessonCaptureFailed,
    )

    fun mapPromoteOutcome(
        requestedTarget: SessionPromoteTarget,
        dto: SessionPromoteResponseDto,
    ): SessionPromoteOutcome? {
        val target = SessionPromoteTarget.fromWire(dto.target) ?: requestedTarget
        val savedPath = if (target == SessionPromoteTarget.PROJECT) dto.prdPath else dto.path
        if (savedPath.isNullOrBlank()) return null
        return SessionPromoteOutcome(
            target = target,
            fileName = dto.fileName?.trim()?.takeIf { it.isNotEmpty() },
            path = dto.path?.trim()?.takeIf { it.isNotEmpty() },
            markdown = dto.markdown,
            action = dto.action?.trim()?.takeIf { it.isNotEmpty() },
            projectId = dto.projectId?.trim()?.takeIf { it.isNotEmpty() },
            projectPath = dto.projectPath?.trim()?.takeIf { it.isNotEmpty() },
            title = dto.title?.trim()?.takeIf { it.isNotEmpty() },
            prdMarkdown = dto.prdMarkdown,
            prdPath = dto.prdPath?.trim()?.takeIf { it.isNotEmpty() },
        )
    }
}
