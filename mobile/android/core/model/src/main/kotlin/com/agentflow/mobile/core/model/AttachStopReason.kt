package com.agentflow.mobile.core.model

import androidx.compose.runtime.Immutable

@Immutable
data class AttachStopReason(
    val summary: String,
    val nextStep: String,
)
