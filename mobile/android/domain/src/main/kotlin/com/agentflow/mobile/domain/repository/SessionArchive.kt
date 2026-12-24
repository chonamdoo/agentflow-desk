package com.agentflow.mobile.domain.repository

data class KeptFolder(val status: String, val reason: String?, val message: String?)

data class SessionArchive(val session: String, val folder: KeptFolder?)
