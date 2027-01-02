package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.data.repository.LoginCallbackRelayPolicy

@Composable
internal fun LoginCallbackRelayField(
    attemptId: String,
    busy: Boolean,
    notice: String?,
    error: String?,
    onRelay: (String) -> Unit,
    disabled: Boolean = LoginCallbackRelayPolicy.isClassBDisabled,
) {
    if (disabled) return
    val tokens = AgentFlowTokens.colors
    var pasted by remember(attemptId) { mutableStateOf("") }
    LaunchedEffect(notice) {
        if (notice != null) pasted = ""
    }
    Column(
        modifier = Modifier.fillMaxWidth().testTag("account-login-relay"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            text = "로그인 뒤 브라우저가 열지 못한 localhost 주소나 화면의 코드를 붙여넣어 주세요.",
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg2,
        )
        OutlinedTextField(
            value = pasted,
            onValueChange = { pasted = it },
            label = { Text("주소 또는 코드") },
            singleLine = true,
            enabled = !busy,
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = false,
                keyboardType = KeyboardType.Uri,
            ),
            modifier = Modifier.fillMaxWidth().testTag("account-login-relay-input"),
        )
        SecondaryActionButton(
            label = if (busy) "전달 중…" else "컴퓨터로 전달",
            onClick = { onRelay(pasted) },
            enabled = !busy && pasted.isNotBlank(),
            modifier = Modifier.fillMaxWidth().testTag("account-login-relay-send"),
        )
        notice?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg2) }
        error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg) }
    }
}
