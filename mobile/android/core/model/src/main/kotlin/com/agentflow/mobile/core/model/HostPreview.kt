package com.agentflow.mobile.core.model

/** What the host itself reports before pairing (`/.well-known/afdesk/environment`, `/api/health`). Absent fields stay null. */
data class HostPreview(
    val environmentId: String? = null,
    val serverVersion: String? = null,
    /** `af` version the host reports; null when it does not know it. Never filled from the server version. */
    val afVersion: String? = null,
)
