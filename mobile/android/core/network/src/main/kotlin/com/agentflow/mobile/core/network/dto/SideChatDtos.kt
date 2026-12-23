package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.Serializable

@Serializable
data class SideChatRequestDto(val question: String)

@Serializable
data class SideChatResponseDto(val sessionId: String = "")
