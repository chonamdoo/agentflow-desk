package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.AgentFlowSegmentedTabs
import com.agentflow.mobile.core.designsystem.components.DsSwitch
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.prefs.DevicePrefsState
import com.agentflow.mobile.prefs.ReadAloudScope

@Composable
internal fun ReadAloudSettings(
    prefs: DevicePrefsState,
    onReadAloud: (Boolean) -> Unit,
    onScope: (ReadAloudScope) -> Unit,
) {
    Column(Modifier.fillMaxWidth().testTag("read-aloud-settings")) {
        SectionLabel("읽어 주기")
        SettingsRow(
            "답변을 소리로 읽기",
            subtitle = "열어 둔 프로젝트 대화와 봇 대화의 답변이 끝나면 읽어요. 조용한 시간에는 읽지 않아요.",
            trailing = { DsSwitch(prefs.readAloud, onReadAloud, Modifier.testTag("read-aloud")) },
        )
        if (prefs.readAloud) {
            SettingsRow("읽을 부분", subtitle = "요약만 고르면 긴 답변은 앞 두 문장만 읽어요.")
            AgentFlowSegmentedTabs(
                ReadAloudScope.entries,
                prefs.readAloudScope,
                ReadAloudScope::label,
                onScope,
                Modifier.testTag("read-aloud-scope"),
            )
        }
    }
}
