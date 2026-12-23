package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class CancelStoppedRunRequestDto(
    val botId: String,
    val runId: String,
    val kind: String = "answer",
    val selectedOption: String = "cancel",
)
