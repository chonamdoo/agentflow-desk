package com.agentflow.mobile.ui.components

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.FormatQuote
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.ui.platform.testTag
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityReason
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityStyle
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val MAX_RAW_READ_BYTES = 24L * 1024L * 1024L
private const val REENCODE_THRESHOLD_BYTES = 2 * 1024 * 1024
private const val MAX_IMAGE_DIMENSION_PX = 2048

@Stable
internal class ChatAttachmentPickerController(
    val launchCamera: () -> Unit,
    val launchPhotoPicker: () -> Unit,
    val launchFilePicker: () -> Unit,
)

@Composable
internal fun rememberChatAttachmentPicker(
    onAttachmentReady: (ChatAttachmentDraft) -> Unit,
    onError: (String) -> Unit,
): ChatAttachmentPickerController {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val latestOnReady by rememberUpdatedState(onAttachmentReady)
    val latestOnError by rememberUpdatedState(onError)
    var pendingCameraFile by remember { mutableStateOf<File?>(null) }

    fun importUri(uri: Uri, fallbackName: String, fallbackMime: String, deleteAfter: File? = null) {
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    readAttachmentFromUri(context, uri, fallbackName, fallbackMime)
                }.also {
                    deleteAfter?.delete()
                }
            }
            result.onSuccess(latestOnReady)
                .onFailure { err ->
                    latestOnError(err.message ?: "첨부 파일을 읽지 못했습니다.")
                }
        }
    }

    fun importUris(uris: List<Uri>, fallbackName: String, fallbackMime: String) {
        if (uris.isEmpty()) return
        val bounded = uris.take(ChatAttachmentDraft.MAX_ATTACHMENTS)
        scope.launch {
            for ((idx, uri) in bounded.withIndex()) {
                val defaultName = if (bounded.size == 1) fallbackName else "${idx + 1}_$fallbackName"
                val result = withContext(Dispatchers.IO) {
                    runCatching {
                        readAttachmentFromUri(context, uri, defaultName, fallbackMime)
                    }
                }
                result.onSuccess(latestOnReady)
                    .onFailure { err ->
                        latestOnError(err.message ?: "첨부 파일을 읽지 못했습니다.")
                    }
            }
            if (uris.size > ChatAttachmentDraft.MAX_ATTACHMENTS) {
                latestOnError("첨부 파일은 최대 ${ChatAttachmentDraft.MAX_ATTACHMENTS}개까지 선택할 수 있습니다.")
            }
        }
    }

    val takePictureLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.TakePicture(),
    ) { captured ->
        val file = pendingCameraFile
        pendingCameraFile = null
        if (!captured || file == null || !file.exists()) {
            file?.delete()
            return@rememberLauncherForActivityResult
        }
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
        importUri(uri, file.name, "image/jpeg", deleteAfter = file)
    }

    fun startCameraCapture() {
        runCatching {
            val dir = File(context.cacheDir, "camera").apply { mkdirs() }
            val file = File(dir, "photo_${System.currentTimeMillis()}.jpg")
            pendingCameraFile = file
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
            takePictureLauncher.launch(uri)
        }.onFailure {
            pendingCameraFile?.delete()
            pendingCameraFile = null
            latestOnError("카메라를 실행하지 못했습니다.")
        }
    }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            startCameraCapture()
        } else {
            latestOnError("카메라 권한이 필요합니다. 앱 설정에서 카메라 권한을 허용해 주세요.")
        }
    }

    val photoPickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickMultipleVisualMedia(ChatAttachmentDraft.MAX_ATTACHMENTS),
    ) { uris ->
        importUris(uris, "photo.jpg", "image/jpeg")
    }

    val filePickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris ->
        importUris(uris, "file.txt", "text/plain")
    }

    return remember(context) {
        ChatAttachmentPickerController(
            launchCamera = {
                val hasCamera = ContextCompat.checkSelfPermission(
                    context,
                    Manifest.permission.CAMERA,
                ) == PackageManager.PERMISSION_GRANTED
                if (hasCamera) {
                    startCameraCapture()
                } else {
                    cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                }
            },
            launchPhotoPicker = {
                photoPickerLauncher.launch(
                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                )
            },
            launchFilePicker = {
                filePickerLauncher.launch(
                    arrayOf(
                        "image/*",
                        "application/pdf",
                        "text/plain",
                        "text/markdown",
                        "text/csv",
                        "application/json",
                    ),
                )
            },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatAttachmentSheet(
    onDismiss: () -> Unit,
    onTakePhoto: () -> Unit,
    onPickPhoto: () -> Unit,
    onPickFile: () -> Unit,
    onOpenRecallQuote: (() -> Unit)? = null,
    showSideChat: Boolean = false,
    sideChatEnabled: Boolean = true,
    sideChatSubtitle: String = "원래 대화를 멈추지 않고 읽기 전용으로 따로 물어봅니다",
    onOpenSideChat: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = tokens.sheetBg,
        contentColor = tokens.fg,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        ) {
            Text(
                text = "첨부하기",
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                modifier = Modifier.padding(bottom = AgentFlowSpacing.s1u),
            )
            AttachmentSheetOption(
                icon = Icons.Rounded.PhotoCamera,
                title = "카메라 촬영",
                subtitle = "지금 화면이나 문서를 찍어 바로 첨부합니다",
                onClick = {
                    onDismiss()
                    onTakePhoto()
                },
            )
            AttachmentSheetOption(
                icon = Icons.Rounded.PhotoLibrary,
                title = "사진 선택",
                subtitle = "갤러리에서 이미지를 최대 4장까지 함께 선택합니다",
                onClick = {
                    onDismiss()
                    onPickPhoto()
                },
            )
            AttachmentSheetOption(
                icon = Icons.Rounded.AttachFile,
                title = "파일 선택",
                subtitle = "PDF, 텍스트, Markdown, JSON, CSV 최대 4개 선택 (개당 8MB)",
                onClick = {
                    onDismiss()
                    onPickFile()
                },
            )
            if (onOpenRecallQuote != null) {
                AttachmentSheetOption(
                    icon = Icons.Rounded.FormatQuote,
                    title = "이전 지시 인용",
                    subtitle = "내가 전에 말한 원문을 확인해 이번 요청에만 인용합니다",
                    modifier = Modifier.testTag("composer-recall-quote-option"),
                    onClick = {
                        onDismiss()
                        onOpenRecallQuote()
                    },
                )
            }
            if (showSideChat) {
                if (sideChatEnabled && onOpenSideChat != null) {
                    AttachmentSheetOption(
                        icon = Icons.Rounded.FormatQuote,
                        title = "잠깐 물어보기",
                        subtitle = sideChatSubtitle,
                        enabled = true,
                        modifier = Modifier.testTag("composer-side-chat-option"),
                        onClick = {
                            onDismiss()
                            onOpenSideChat()
                        },
                    )
                } else {
                    NaraUnsupportedCapabilityReason(
                        label = "잠깐 물어보기",
                        reason = sideChatSubtitle,
                        style = NaraUnsupportedCapabilityStyle.ROW,
                        testTag = "composer-side-chat-option",
                    )
                }
            }
        }
    }
}

@Composable
private fun AttachmentSheetOption(
    icon: ImageVector,
    title: String,
    subtitle: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = title, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s3u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = tokens.fg2,
            modifier = Modifier.size(AgentFlowLegacySpacing.dp22),
        )
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                color = tokens.fg,
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
    }
}

private fun readAttachmentFromUri(
    context: Context,
    uri: Uri,
    fallbackName: String,
    fallbackMime: String,
): ChatAttachmentDraft {
    val resolver = context.contentResolver
    var displayName = fallbackName
    resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) {
            val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (idx >= 0) {
                cursor.getString(idx)?.takeIf { it.isNotBlank() }?.let { displayName = it }
            }
        }
    }
    val detectedMime = resolver.getType(uri)?.takeIf { it.isNotBlank() }
        ?: inferMimeFromName(displayName)
        ?: fallbackMime

    val rawBytes = resolver.openInputStream(uri)?.use { stream ->
        readBoundedBytes(stream, MAX_RAW_READ_BYTES)
    } ?: throw IllegalStateException("선택한 파일을 열 수 없습니다.")

    val (finalBytes, finalMime, finalName) = normalizePayload(rawBytes, detectedMime, displayName)
    if (finalBytes.size > ChatAttachmentDraft.MAX_SINGLE_BYTES) {
        throw IllegalStateException("첨부 파일은 1개당 최대 8MB까지 보낼 수 있습니다.")
    }
    val b64 = Base64.encodeToString(finalBytes, Base64.NO_WRAP)
    return ChatAttachmentDraft(
        id = UUID.randomUUID().toString(),
        name = finalName,
        mimeType = finalMime,
        dataBase64 = b64,
        sizeBytes = finalBytes.size.toLong(),
    )
}

private fun readBoundedBytes(stream: java.io.InputStream, maxBytes: Long): ByteArray {
    val out = ByteArrayOutputStream()
    val buf = ByteArray(16 * 1024)
    var total = 0L
    while (true) {
        val read = stream.read(buf)
        if (read <= 0) break
        total += read
        if (total > maxBytes) {
            throw IllegalStateException("파일 크기가 너무 큽니다. 8MB 이하의 파일을 선택해 주세요.")
        }
        out.write(buf, 0, read)
    }
    if (total == 0L) {
        throw IllegalStateException("빈 파일은 첨부할 수 없습니다.")
    }
    return out.toByteArray()
}

private fun normalizePayload(
    rawBytes: ByteArray,
    mimeType: String,
    displayName: String,
): Triple<ByteArray, String, String> {
    val lowerMime = mimeType.substringBefore(';').trim().lowercase()
    val isImage = lowerMime.startsWith("image/")
    if (!isImage) {
        return Triple(rawBytes, lowerMime, displayName)
    }
    val supportedDirect = lowerMime == "image/jpeg" ||
        lowerMime == "image/png" ||
        lowerMime == "image/webp" ||
        lowerMime == "image/gif"
    if (supportedDirect && rawBytes.size <= REENCODE_THRESHOLD_BYTES) {
        return Triple(rawBytes, lowerMime, displayName)
    }
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size, bounds)
    var sampleSize = 1
    while (bounds.outWidth / sampleSize > MAX_IMAGE_DIMENSION_PX ||
        bounds.outHeight / sampleSize > MAX_IMAGE_DIMENSION_PX
    ) {
        sampleSize *= 2
    }
    val decodeOpts = BitmapFactory.Options().apply { inSampleSize = sampleSize }
    val bitmap = BitmapFactory.decodeByteArray(rawBytes, 0, rawBytes.size, decodeOpts)
        ?: return Triple(rawBytes, lowerMime, displayName)
    val compressed = ByteArrayOutputStream()
    bitmap.compress(Bitmap.CompressFormat.JPEG, 85, compressed)
    bitmap.recycle()
    val jpgName = displayName.substringBeforeLast('.', displayName) + ".jpg"
    return Triple(compressed.toByteArray(), "image/jpeg", jpgName)
}

private fun inferMimeFromName(name: String): String? = when (name.substringAfterLast('.', "").lowercase()) {
    "jpg", "jpeg" -> "image/jpeg"
    "png" -> "image/png"
    "webp" -> "image/webp"
    "gif" -> "image/gif"
    "pdf" -> "application/pdf"
    "md", "markdown" -> "text/markdown"
    "csv" -> "text/csv"
    "json" -> "application/json"
    "txt", "log" -> "text/plain"
    else -> null
}
