package com.agentflow.mobile.core.network.api

import kotlinx.serialization.Serializable

@Serializable
data class SessionWorktreeDto(
    val status: String = "",
    val reason: String? = null,
    val message: String? = null,
)
