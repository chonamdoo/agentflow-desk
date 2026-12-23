package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.AgentFlowSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope

@Composable
internal fun ReadAloudScopeSetting(prefs: DevicePrefsState, onScope: (ReadAloudScope) -> Unit) {
    if (!prefs.readAloud) return
    SettingsRow("읽을 부분", subtitle = "요약만 고르면 긴 답변은 앞 두 문장만 읽어요.")
    AgentFlowSegmentedTabs(
        ReadAloudScope.entries,
        prefs.readAloudScope,
        ReadAloudScope::label,
        onScope,
        Modifier.testTag("read-aloud-scope"),
    )
}
