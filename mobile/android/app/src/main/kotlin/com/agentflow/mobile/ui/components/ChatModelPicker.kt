package com.agentflow.mobile.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowDropDown
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.model.ChatModelOption

@Composable
internal fun ChatModelPicker(
    threadId: String,
    selected: ChatModelOption?,
    enabled: Boolean,
    onLoad: suspend (String) -> Result<List<ChatModelOption>>,
    onSelect: (ChatModelOption?) -> Unit,
) {
    var open by remember(threadId) { mutableStateOf(false) }
    Box(Modifier.padding(horizontal = 12.dp)) {
        TextButton(onClick = { open = true }, enabled = enabled && threadId.isNotBlank()) {
            Text(
                text = "모델 · ${selected?.label ?: "기본 모델"}",
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Icon(Icons.Rounded.ArrowDropDown, contentDescription = null)
        }
        if (open) {
            var result by remember { mutableStateOf<Result<List<ChatModelOption>>?>(null) }
            LaunchedEffect(threadId) { result = onLoad(threadId) }
            DropdownMenu(expanded = true, onDismissRequest = { open = false }, modifier = Modifier.heightIn(max = 360.dp)) {
                DropdownMenuItem(text = { Text("기본 모델") }, onClick = {
                    onSelect(null)
                    open = false
                })
                val choices = result?.getOrNull().orEmpty()
                if (choices.isEmpty()) {
                    val message = when {
                        result == null -> "모델 목록을 불러오는 중…"
                        result?.isFailure == true -> result?.exceptionOrNull()?.message ?: "모델 목록을 불러오지 못했습니다"
                        else -> "선택할 수 있는 구독 모델이 없습니다"
                    }
                    DropdownMenuItem(text = { Text(message) }, enabled = false, onClick = {})
                }
                choices.forEach { option ->
                    DropdownMenuItem(text = { Text(option.label) }, onClick = {
                        onSelect(option)
                        open = false
                    })
                }
            }
        }
    }
}
