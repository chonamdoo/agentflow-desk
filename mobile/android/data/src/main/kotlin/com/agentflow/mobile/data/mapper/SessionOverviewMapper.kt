package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionGithubIssueSummary
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionGithubPrSummary
import com.agentflow.mobile.core.model.SessionOverviewFormatter
import com.agentflow.mobile.core.network.dto.ArtifactResponseDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.SessionFlowResponseDto
import com.agentflow.mobile.core.network.dto.SessionGithubResponseDto
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json

object SessionOverviewMapper {
    private val json = Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

    fun mapFlow(dto: SessionFlowResponseDto?): SessionFlowSnapshot {
        val steps = dto?.steps.orEmpty()
            .mapNotNull { step ->
                val title = step.label.trim().ifEmpty { step.title.trim() }
                if (title.isEmpty()) return@mapNotNull null
                val owner = step.ownerName.trim().ifEmpty { step.owner.trim() }
                SessionFlowStep(
                    title = title,
                    owner = owner,
                    state = SessionFlowStepState.fromWire(step.status ?: step.state),
                    id = step.id.trim(),
                    ownerKind = step.ownerKind.trim(),
                    providerId = step.providerId?.trim().orEmpty(),
                )
            }
        return SessionFlowSnapshot(
            steps = steps,
            sessionId = dto?.sessionId?.trim().orEmpty(),
            editable = dto?.editable == true,
        )
    }

    fun mapArtifacts(dtos: List<ArtifactResponseDto>?): List<SessionArtifactSummary> =
        dtos.orEmpty()
            .mapNotNull { dto ->
                val id = dto.id.trim()
                val name = dto.name.trim()
                if (id.isEmpty() || name.isEmpty()) return@mapNotNull null
                val kind = dto.kind.trim()
                val mediaType = dto.mediaType.trim()
                SessionArtifactSummary(
                    id = id,
                    kind = kind,
                    name = name,
                    mediaType = mediaType,
                    sizeBytes = dto.sizeBytes.coerceAtLeast(0L),
                    createdAt = dto.createdAt.trim(),
                    isExecutable = SessionOverviewFormatter.isExecutableArtifact(
                        name = name,
                        mediaType = mediaType,
                        kind = kind,
                        path = dto.path,
                        serverFlag = dto.isExecutable,
                    ),
                )
            }

    fun mapGithub(dto: SessionGithubResponseDto?): SessionGithubLinks {
        val issue = dto?.issue?.takeIf { it.number > 0 }?.let {
            SessionGithubIssueSummary(
                number = it.number,
                url = it.url.trim(),
                title = it.title?.trim().orEmpty(),
            )
        }
        val pr = dto?.pr?.takeIf { it.number > 0 }?.let {
            SessionGithubPrSummary(
                id = it.id.trim(),
                number = it.number,
                title = it.title.trim(),
                url = it.url?.trim().orEmpty(),
                state = it.state.trim(),
                headBranch = it.headBranch.trim(),
                baseBranch = it.baseBranch.trim(),
            )
        }
        return SessionGithubLinks(issue = issue, pr = pr)
    }

    fun mapDiff(dto: DiffResultDto?): SessionDiffSummary? {
        if (dto == null) return null
        val files = dto.files
        if (files.isEmpty()) return SessionDiffSummary()
        return SessionDiffSummary(
            additions = files.sumOf { it.additions.coerceAtLeast(0) },
            deletions = files.sumOf { it.deletions.coerceAtLeast(0) },
            fileCount = files.size,
        )
    }

    fun decodeFlow(rawJson: String): SessionFlowSnapshot {
        val dto = runCatching {
            json.decodeFromString(SessionFlowResponseDto.serializer(), rawJson)
        }.getOrNull()
        return mapFlow(dto)
    }

    fun decodeArtifacts(rawJson: String): List<SessionArtifactSummary> {
        val dtos = runCatching {
            json.decodeFromString(ListSerializer(ArtifactResponseDto.serializer()), rawJson)
        }.getOrNull()
        return mapArtifacts(dtos)
    }

    fun decodeGithub(rawJson: String): SessionGithubLinks {
        val dto = runCatching {
            json.decodeFromString(SessionGithubResponseDto.serializer(), rawJson)
        }.getOrNull()
        return mapGithub(dto)
    }
}
