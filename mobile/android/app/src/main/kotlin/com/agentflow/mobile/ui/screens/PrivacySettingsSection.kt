package com.agentflow.mobile.ui.screens

import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import com.agentflow.mobile.R
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.notification.hasNotificationPermission
import com.agentflow.mobile.core.model.PrimaryUiLabels
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject

internal enum class AndroidPrivacyPermissionState(val wireValue: String, val labelRes: Int) {
    GRANTED("granted", R.string.privacy_permission_granted),
    DENIED("not_granted_or_prompt", R.string.privacy_permission_not_granted_or_prompt),
    UNVERIFIABLE("unverifiable", R.string.privacy_permission_unverifiable),
}

internal data class AndroidPrivacyPermissionRow(
    val id: String,
    val label: String,
    val detail: String,
    val state: AndroidPrivacyPermissionState,
    val canOpenAppSettings: Boolean,
)

internal object PrivacySettingsModel {
    fun shouldRefreshOnResume(permissionsExpanded: Boolean, previewOpen: Boolean): Boolean =
        permissionsExpanded || previewOpen

    fun buildPermissionRows(
        notificationsGranted: Boolean,
        microphoneGranted: Boolean,
        cameraGranted: Boolean,
        calendarGranted: Boolean,
    ): List<AndroidPrivacyPermissionRow> {
        val deviceDetail = "이 기기에서 읽기 전용으로 확인한 상태입니다."
        val hostUnknown = "연결된 컴퓨터의 권한 상태는 이 기기에서 직접 확인할 수 없습니다."
        val unknown = "이 기기에서 직접 조회할 수 없습니다. 시스템 설정에서 확인하세요."
        return listOf(
            AndroidPrivacyPermissionRow(
                id = "notifications",
                label = "알림",
                detail = deviceDetail,
                state = if (notificationsGranted) AndroidPrivacyPermissionState.GRANTED else AndroidPrivacyPermissionState.DENIED,
                canOpenAppSettings = true,
            ),
            AndroidPrivacyPermissionRow(
                id = "microphone",
                label = "마이크",
                detail = deviceDetail,
                state = if (microphoneGranted) AndroidPrivacyPermissionState.GRANTED else AndroidPrivacyPermissionState.DENIED,
                canOpenAppSettings = true,
            ),
            AndroidPrivacyPermissionRow(
                id = "camera",
                label = "카메라",
                detail = deviceDetail,
                state = if (cameraGranted) AndroidPrivacyPermissionState.GRANTED else AndroidPrivacyPermissionState.DENIED,
                canOpenAppSettings = true,
            ),
            AndroidPrivacyPermissionRow(
                id = "calendar",
                label = "캘린더",
                detail = deviceDetail,
                state = if (calendarGranted) AndroidPrivacyPermissionState.GRANTED else AndroidPrivacyPermissionState.DENIED,
                canOpenAppSettings = true,
            ),
            AndroidPrivacyPermissionRow(
                id = "host_accessibility",
                label = "손쉬운 사용 (호스트)",
                detail = hostUnknown,
                state = AndroidPrivacyPermissionState.UNVERIFIABLE,
                canOpenAppSettings = false,
            ),
            AndroidPrivacyPermissionRow(
                id = "host_screen_recording",
                label = "화면 기록 (호스트)",
                detail = hostUnknown,
                state = AndroidPrivacyPermissionState.UNVERIFIABLE,
                canOpenAppSettings = false,
            ),
            AndroidPrivacyPermissionRow(
                id = "usb",
                label = "USB 기기",
                detail = unknown,
                state = AndroidPrivacyPermissionState.UNVERIFIABLE,
                canOpenAppSettings = false,
            ),
            AndroidPrivacyPermissionRow(
                id = "bluetooth",
                label = "Bluetooth",
                detail = unknown,
                state = AndroidPrivacyPermissionState.UNVERIFIABLE,
                canOpenAppSettings = false,
            ),
        )
    }

    private val prettyJson = Json { prettyPrint = true }

    fun buildRedactedDiagnosticsPreview(
        connected: Boolean,
        scopeRawValue: String?,
        serverVersion: String?,
        rows: List<AndroidPrivacyPermissionRow>,
    ): String = prettyJson.encodeToString(
        kotlinx.serialization.json.JsonObject.serializer(),
        buildJsonObject {
            put("schema", "afdesk.privacy-diagnostics-preview.v1")
            put("platform", "android")
            put("redacted", true)
            put("autoSent", false)
            putJsonArray("excluded") {
                add("conversation_content")
                add("account_credentials")
                add("api_keys")
                add("raw_env")
                add("local_paths")
            }
            put("usageTelemetry", "not_collected")
            put("connected", connected)
            put(
                "serverVersion",
                serverVersion?.takeIf { it.isNotBlank() }?.let { kotlinx.serialization.json.JsonPrimitive(it) } ?: JsonNull,
            )
            putJsonObject("searchScope") {
                put("mode", "server_host_transcript_search")
                put("scope", scopeRawValue ?: "none")
                put("perDeviceIndexingToggleSupported", false)
            }
            putJsonObject("permissions") {
                rows.forEach { put(it.id, it.state.wireValue) }
            }
        },
    )
}

internal fun LazyListScope.privacySettingsSection(
    connected: Boolean,
    scopeRawValue: String?,
    serverVersion: String?,
    onOpenUsage: () -> Unit,
) {
    item {
        PrivacySettingsContent(
            connected = connected,
            scopeRawValue = scopeRawValue,
            serverVersion = serverVersion,
            onOpenUsage = onOpenUsage,
        )
    }
}

@Composable
private fun PrivacySettingsContent(
    connected: Boolean,
    scopeRawValue: String?,
    serverVersion: String?,
    onOpenUsage: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val tokens = AgentFlowTokens.colors
    var previewOpen by rememberSaveable { mutableStateOf(false) }
    var permissionsExpanded by rememberSaveable { mutableStateOf(false) }
    var copyMessage by remember { mutableStateOf<String?>(null) }
    var resumeTick by remember { mutableIntStateOf(0) }

    DisposableEffect(lifecycleOwner, permissionsExpanded, previewOpen) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME && PrivacySettingsModel.shouldRefreshOnResume(permissionsExpanded, previewOpen)) {
                resumeTick += 1
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    val rows = remember(context, permissionsExpanded, previewOpen, resumeTick) {
        PrivacySettingsModel.buildPermissionRows(
            notificationsGranted = context.hasNotificationPermission(),
            microphoneGranted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.RECORD_AUDIO,
            ) == PackageManager.PERMISSION_GRANTED,
            cameraGranted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.CAMERA,
            ) == PackageManager.PERMISSION_GRANTED,
            calendarGranted = ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.READ_CALENDAR,
            ) == PackageManager.PERMISSION_GRANTED,
        )
    }

    val previewText = remember(previewOpen, connected, scopeRawValue, serverVersion, rows) {
        if (!previewOpen) {
            ""
        } else {
            PrivacySettingsModel.buildRedactedDiagnosticsPreview(
                connected = connected,
                scopeRawValue = scopeRawValue,
                serverVersion = serverVersion,
                rows = rows,
            )
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        SectionLabel("개인정보 · 사용 통계")
        NaraForm {
            NaraRow(
                title = "익명 사용 통계 공유",
                subtitle = "외부 통계 수집·발송 기능이 없습니다. 토큰·비용은 사용량 화면에서 로컬 기록만 확인합니다.",
                trailing = "전송 안 함",
            )
            HorizontalDivider(color = tokens.line)
            NaraRow(
                title = "사용량 보기",
                subtitle = "사용 통계 공유와 분리된 로컬 사용량·예산 화면",
                onClick = onOpenUsage,
            )
            HorizontalDivider(color = tokens.line)
            NaraRow(
                title = "진단 자료",
                subtitle = "대화 본문과 계정 정보 제외 · 복사하기 전에는 전송되지 않습니다.",
                trailing = if (previewOpen) "닫기" else "미리보기",
                onClick = {
                    copyMessage = null
                    previewOpen = !previewOpen
                },
                modifier = Modifier.testTag("privacy-diagnostics-preview-toggle"),
            )
            if (previewOpen) {
                HorizontalDivider(color = tokens.line)
                Text(
                    text = previewText,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg2,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(AgentFlowSpacing.s3u)
                        .testTag("privacy-diagnostics-json"),
                )
                NaraRow(
                    title = "진단 내용 복사",
                    subtitle = "자동 전송 없음",
                    onClick = {
                        val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                        if (manager != null) {
                            manager.setPrimaryClip(ClipData.newPlainText("nara-diagnostics", previewText))
                            copyMessage = "클립보드에 복사했습니다. 외부로 전송되지 않았습니다."
                        } else {
                            copyMessage = "클립보드에 복사하지 못했습니다."
                        }
                    },
                    modifier = Modifier.testTag("privacy-diagnostics-copy-btn"),
                )
            }
        }
        copyMessage?.let { msg ->
            NaraNote(title = "진단 자료", reason = msg)
        }

        SectionLabel("기기별 권한")
        NaraForm {
            NaraRow(
                title = "이 기기에서 사용하는 권한",
                subtitle = "직접 확인할 수 있는 권한과 확인할 수 없는 상태를 구분합니다.",
                trailing = if (permissionsExpanded) "접기" else "보기",
                onClick = { permissionsExpanded = !permissionsExpanded },
                modifier = Modifier.testTag("privacy-permissions-toggle"),
            )
            if (permissionsExpanded) {
                val notGrantedOrPromptDetail = stringResource(R.string.privacy_permission_not_granted_or_prompt_detail)
                rows.forEach { row ->
                    HorizontalDivider(color = tokens.line)
                    if (row.state == AndroidPrivacyPermissionState.DENIED) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = AgentFlowComponentSize.controlMd)
                                .then(
                                    if (row.canOpenAppSettings) {
                                        Modifier.clickable(role = Role.Button) { openAndroidAppDetailsSettings(context) }
                                    } else {
                                        Modifier
                                    },
                                )
                                .semantics(mergeDescendants = true) {}
                                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u)
                                .testTag("privacy-permission-row-${row.id}"),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                        ) {
                            Text(
                                text = row.label,
                                style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.Medium),
                                color = tokens.fg2,
                            )
                            Text(
                                text = stringResource(row.state.labelRes),
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.needs,
                            )
                            Text(
                                text = notGrantedOrPromptDetail,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg3,
                            )
                        }
                    } else {
                        NaraRow(
                            title = row.label,
                            subtitle = row.detail,
                            trailing = stringResource(row.state.labelRes),
                            onClick = if (row.canOpenAppSettings) {
                                { openAndroidAppDetailsSettings(context) }
                            } else {
                                null
                            },
                        )
                    }
                }
            }
        }

        SectionLabel("대화 검색 범위")
        NaraForm {
            NaraRow(
                title = "연결된 서버 기록 검색",
                subtitle = "현재 서버는 기기별 색인 끄기 설정을 제공하지 않습니다. 사용 통계·진단과 분리되어 있습니다.",
                trailing = scopeRawValue?.let { PrimaryUiLabels.mobileScopeLabelKo(it) } ?: "연결 안 됨",
            )
        }
    }
}

private fun openAndroidAppDetailsSettings(context: Context) {
    val intent = Intent(
        Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
        Uri.fromParts("package", context.packageName, null),
    ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    runCatching { context.startActivity(intent) }
}
