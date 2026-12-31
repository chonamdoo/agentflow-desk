package com.agentflow.mobile.ui.components

import androidx.compose.runtime.staticCompositionLocalOf
import com.agentflow.mobile.core.model.ProviderAccountDirectory
import com.agentflow.mobile.core.model.ProviderDirectory

internal val LocalProviderDirectory = staticCompositionLocalOf { ProviderDirectory() }
internal val LocalProviderAccounts = staticCompositionLocalOf { ProviderAccountDirectory.EMPTY }
