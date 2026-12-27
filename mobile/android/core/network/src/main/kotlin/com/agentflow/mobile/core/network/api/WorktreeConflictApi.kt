package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.network.dto.WorktreeConflictsResponseDto
import retrofit2.Response
import retrofit2.http.GET
import retrofit2.http.Path

interface WorktreeConflictApi {
    @GET("/api/projects/{id}/worktree-conflicts")
    suspend fun getWorktreeConflicts(
        @Path("id") projectId: String,
    ): Response<WorktreeConflictsResponseDto>
}
