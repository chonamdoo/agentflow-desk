package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.SessionResultDto
import com.agentflow.mobile.domain.repository.KeptFolder
import com.agentflow.mobile.domain.repository.SessionArchive

internal fun SessionResultDto.toSessionArchive() = SessionArchive(
    session = session.id,
    folder = worktree?.let { KeptFolder(it.status, it.reason, it.message) },
)
