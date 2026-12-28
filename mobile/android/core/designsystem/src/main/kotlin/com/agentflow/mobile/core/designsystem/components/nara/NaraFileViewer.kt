package com.agentflow.mobile.core.designsystem.components.nara

import android.graphics.Bitmap
import android.graphics.pdf.PdfRenderer
import android.media.MediaPlayer
import android.os.ParcelFileDescriptor
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.VideoView
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AudioFile
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Code
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.GridView
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.InsertDriveFile
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PictureAsPdf
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.VideoFile
import androidx.compose.material.icons.rounded.ViewList
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import coil3.compose.AsyncImage
import coil3.request.CachePolicy
import coil3.request.ImageRequest
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoundedJsonNode
import com.agentflow.mobile.core.model.BoundedJsonParseResult
import com.agentflow.mobile.core.model.BoundedJsonParser
import com.agentflow.mobile.core.model.CsvParseResult
import com.agentflow.mobile.core.model.CsvRfc4180Parser
import com.agentflow.mobile.core.model.ExecutableApprovalKey
import com.agentflow.mobile.core.model.FileMetaResponse
import com.agentflow.mobile.core.model.FileViewerContent
import com.agentflow.mobile.core.model.FileViewerContentMode
import com.agentflow.mobile.core.model.FileViewerLayoutMode
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.FileViewerPhase
import com.agentflow.mobile.core.model.FileViewerState
import com.agentflow.mobile.core.model.GalleryItem
import com.agentflow.mobile.core.model.ViewerKind
import com.agentflow.mobile.core.model.middleTruncateFilename
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileInputStream
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

@Composable
fun NaraFileViewer(
    state: FileViewerState,
    modifier: Modifier = Modifier,
    galleryThumbnails: Map<String, ByteArray> = emptyMap(),
    onLayoutModeChange: (FileViewerLayoutMode) -> Unit = {},
    onContentModeChange: (FileViewerContentMode) -> Unit = {},
    onSelectGalleryItem: (GalleryItem, Int) -> Unit = { _, _ -> },
    onOpenLightbox: (Int) -> Unit = {},
    onConfirmExecutableRead: (ExecutableApprovalKey) -> Unit = {},
    onCancelExecutable: () -> Unit = {},
    onReload: () -> Unit = {},
    onShare: (() -> Unit)? = null,
    onBack: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var localLayoutMode by remember(state.layoutMode) { mutableStateOf(state.layoutMode) }
    var localContentMode by remember(state.activePath, state.contentMode) { mutableStateOf(state.contentMode) }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.bg)
            .testTag("nara-file-viewer"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        val meta = state.meta
        val allowShareForMeta = state.canShare &&
            meta != null &&
            !meta.isExecutableFile
        if (meta != null || onBack != null) {
            FileViewerHeader(
                title = meta?.name ?: state.gallery?.dir?.ifBlank { "파일" } ?: "파일",
                subtitle = meta?.let { formatByteSize(it.sizeBytes) },
                layoutMode = if (meta == null && state.gallery != null) localLayoutMode else null,
                onLayoutModeChange = { next ->
                    localLayoutMode = next
                    onLayoutModeChange(next)
                },
                onBack = onBack,
                onShare = if (allowShareForMeta) onShare else null,
            )
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f, fill = false),
        ) {
            when (val phase = state.phase) {
                FileViewerPhase.Idle -> {
                    val gallery = state.gallery
                    if (gallery != null) {
                        if (gallery.items.isEmpty()) {
                            NaraNote(title = "이 폴더에 파일이 없어요.")
                        } else {
                            GalleryBrowser(
                                items = gallery.items,
                                truncated = gallery.truncated,
                                layoutMode = localLayoutMode,
                                thumbnails = galleryThumbnails,
                                onSelectItem = onSelectGalleryItem,
                            )
                        }
                    } else {
                        NaraNote(title = "표시할 파일이 없어요.")
                    }
                }
                FileViewerPhase.Loading -> {
                    NaraNote(title = "파일을 불러오는 중이에요.")
                }
                is FileViewerPhase.Forbidden -> {
                    NaraNote(title = phase.message, isError = true)
                }
                is FileViewerPhase.ReloadRequired -> {
                    NaraNote(
                        title = phase.message,
                        actionLabel = "새로고침",
                        onAction = onReload,
                        tone = NoticeTone.WARN,
                    )
                }
                is FileViewerPhase.TooLarge -> {
                    NaraNote(
                        title = phase.message,
                        reason = if (allowShareForMeta && onShare != null) "허용된 파일은 공유로 열어 볼 수 있어요." else null,
                        tone = NoticeTone.WARN,
                    )
                }
                is FileViewerPhase.Unsupported -> {
                    NaraNote(
                        title = phase.message,
                        reason = if (allowShareForMeta && onShare != null) "허용된 파일은 공유로 열어 볼 수 있어요." else null,
                        tone = NoticeTone.INFO,
                    )
                }
                is FileViewerPhase.Failed -> {
                    NaraNote(
                        title = phase.message,
                        actionLabel = "다시 시도",
                        onAction = onReload,
                        isError = true,
                    )
                }
                is FileViewerPhase.ExecutableWarning -> {
                    ExecutableWarningPanel(
                        fileName = meta?.name ?: phase.key.path,
                        onConfirmRead = { onConfirmExecutableRead(phase.key) },
                        onCancel = onCancelExecutable,
                    )
                }
                FileViewerPhase.Ready -> {
                    if (meta == null) {
                        NaraNote(title = "표시할 파일이 없어요.")
                    } else {
                        Column(
                            modifier = Modifier.fillMaxWidth(),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        ) {
                            if (meta.isExecutableFile) {
                                NaraNote(
                                    title = "실행 가능한 파일이에요. 읽기 전용 내용만 표시해요.",
                                    tone = NoticeTone.WARN,
                                )
                            }
                            key(meta.path, meta.etag) {
                                ReadyFileContent(
                                    meta = meta,
                                    content = state.content,
                                    contentMode = localContentMode,
                                    onContentModeChange = { next ->
                                        localContentMode = next
                                        onContentModeChange(next)
                                    },
                                    galleryIndex = state.gallery?.items?.indexOfFirst { it.path == meta.path }?.coerceAtLeast(0) ?: 0,
                                    onOpenLightbox = onOpenLightbox,
                                    canShare = allowShareForMeta,
                                    onShare = onShare,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun FileViewerHeader(
    title: String,
    subtitle: String?,
    layoutMode: FileViewerLayoutMode?,
    onLayoutModeChange: (FileViewerLayoutMode) -> Unit,
    onBack: (() -> Unit)?,
    onShare: (() -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .padding(horizontal = AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        if (onBack != null) {
            IconButton(
                onClick = onBack,
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlMd)
                    .semantics { contentDescription = "뒤로" },
            ) {
                Icon(
                    imageVector = DsIcons.Back,
                    contentDescription = null,
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
        }
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = middleTruncateFilename(title),
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Clip,
            )
            if (!subtitle.isNullOrBlank()) {
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                )
            }
        }
        if (layoutMode != null) {
            IconButton(
                onClick = {
                    val next = if (layoutMode == FileViewerLayoutMode.LIST) {
                        FileViewerLayoutMode.GRID
                    } else {
                        FileViewerLayoutMode.LIST
                    }
                    onLayoutModeChange(next)
                },
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlMd)
                    .testTag("nara-file-viewer-layout-toggle"),
            ) {
                Icon(
                    imageVector = if (layoutMode == FileViewerLayoutMode.LIST) {
                        Icons.Rounded.GridView
                    } else {
                        Icons.Rounded.ViewList
                    },
                    contentDescription = if (layoutMode == FileViewerLayoutMode.LIST) "격자 보기" else "목록 보기",
                    tint = tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
        }
        if (onShare != null) {
            IconButton(
                onClick = onShare,
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlMd)
                    .testTag("nara-file-viewer-share"),
            ) {
                Icon(
                    imageVector = Icons.Rounded.Share,
                    contentDescription = "공유",
                    tint = tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
        }
    }
}

@Composable
private fun GalleryBrowser(
    items: List<GalleryItem>,
    truncated: Boolean,
    layoutMode: FileViewerLayoutMode,
    thumbnails: Map<String, ByteArray>,
    onSelectItem: (GalleryItem, Int) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val rasterLoader = rememberIsolatedLocalImageLoader(allowSanitizedSvg = false)
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        if (truncated) {
            NaraNote(title = "불러온 항목만 표시해요. 일부 파일은 생략됐어요.")
        }
        if (layoutMode == FileViewerLayoutMode.GRID) {
            LazyVerticalGrid(
                columns = GridCells.Fixed(2),
                contentPadding = PaddingValues(AgentFlowSpacing.s2u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("nara-file-viewer-grid"),
            ) {
                itemsIndexed(items, key = { _, item -> item.path }) { index, item ->
                    val shape = RoundedCornerShape(AgentFlowRadius.md)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(shape)
                            .background(tokens.s1, shape)
                            .border(AgentFlowBorder.hairline, tokens.line, shape)
                            .clickable(role = Role.Button) { onSelectItem(item, index) }
                            .padding(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    ) {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .aspectRatio(1f)
                                .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                .background(tokens.s2),
                            contentAlignment = Alignment.Center,
                        ) {
                            val bytes = thumbnails[item.path]
                            if (bytes != null && item.viewerKind == ViewerKind.IMAGE) {
                                val context = LocalContext.current
                                val req = remember(context, item.path, bytes) {
                                    ImageRequest.Builder(context)
                                        .data(bytes)
                                        .memoryCachePolicy(CachePolicy.DISABLED)
                                        .diskCachePolicy(CachePolicy.DISABLED)
                                        .networkCachePolicy(CachePolicy.DISABLED)
                                        .build()
                                }
                                AsyncImage(
                                    model = req,
                                    imageLoader = rasterLoader,
                                    contentDescription = item.name,
                                    contentScale = ContentScale.Crop,
                                    modifier = Modifier.fillMaxSize(),
                                )
                            } else {
                                Icon(
                                    imageVector = iconForViewerKind(item.viewerKind),
                                    contentDescription = null,
                                    tint = tokens.fg3,
                                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                                )
                            }
                        }
                        Text(
                            text = middleTruncateFilename(item.name, maxChars = 20),
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg,
                            maxLines = 1,
                            overflow = TextOverflow.Clip,
                        )
                    }
                }
            }
        } else {
            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("nara-file-viewer-list"),
                contentPadding = PaddingValues(horizontal = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                itemsIndexed(items, key = { _, item -> item.path }) { index, item ->
                    NaraRow(
                        title = item.name,
                        subtitle = formatByteSize(item.sizeBytes),
                        leading = {
                            Icon(
                                imageVector = iconForViewerKind(item.viewerKind),
                                contentDescription = null,
                                tint = tokens.fg3,
                                modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                            )
                        },
                        onClick = { onSelectItem(item, index) },
                    )
                }
            }
        }
    }
}

@Composable
private fun ExecutableWarningPanel(
    fileName: String,
    onConfirmRead: () -> Unit,
    onCancel: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.needs, shape)
            .padding(AgentFlowSpacing.s4u)
            .testTag("nara-file-viewer-executable-warning"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Text(
            text = "실행하면 이 기기의 파일이 바뀔 수 있어요",
            style = MaterialTheme.typography.titleMedium,
            color = tokens.fg,
        )
        Text(
            text = "${fileName}은(는) 실행 파일이에요. 자동으로 실행하거나 미리 열지 않아요.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            PrimaryActionButton(
                label = "취소",
                onClick = onCancel,
                modifier = Modifier.weight(1f),
            )
            SecondaryActionButton(
                label = "내용 보기",
                onClick = onConfirmRead,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun ReadyFileContent(
    meta: FileMetaResponse,
    content: FileViewerContent,
    contentMode: FileViewerContentMode,
    onContentModeChange: (FileViewerContentMode) -> Unit,
    galleryIndex: Int,
    onOpenLightbox: (Int) -> Unit,
    canShare: Boolean,
    onShare: (() -> Unit)?,
) {
    if (meta.isExecutableFile) {
        val text = (content as? FileViewerContent.TextPayload)?.text
        if (text != null) {
            SelectableCodeViewer(text = text)
        } else {
            BinaryMetaSummary(meta = meta, canShare = canShare, onShare = onShare)
        }
        return
    }
    when (meta.viewerKind) {
        ViewerKind.HTML -> {
            val payload = content as? FileViewerContent.TextPayload
            if (payload == null) {
                NaraNote(title = "HTML 내용을 불러오지 못했어요.")
            } else {
                HtmlViewerSection(
                    sanitizedHtml = payload.sanitizedPreview,
                    isSanitizedHtml = payload.isSanitizedHtml,
                    sourceText = payload.text,
                    contentMode = contentMode,
                    onContentModeChange = onContentModeChange,
                )
            }
        }
        ViewerKind.MARKDOWN -> {
            val text = (content as? FileViewerContent.TextPayload)?.text.orEmpty()
            MarkdownViewerSection(
                text = text,
                contentMode = contentMode,
                onContentModeChange = onContentModeChange,
            )
        }
        ViewerKind.CSV -> {
            val text = (content as? FileViewerContent.TextPayload)?.text.orEmpty()
            CsvViewerSection(
                text = text,
                mimeType = meta.mimeType,
                contentMode = contentMode,
                onContentModeChange = onContentModeChange,
            )
        }
        ViewerKind.JSON -> {
            val text = (content as? FileViewerContent.TextPayload)?.text.orEmpty()
            JsonViewerSection(
                text = text,
                contentMode = contentMode,
                onContentModeChange = onContentModeChange,
            )
        }
        ViewerKind.CODE, ViewerKind.UNKNOWN -> {
            val text = (content as? FileViewerContent.TextPayload)?.text
            if (text != null) {
                SelectableCodeViewer(text = text)
            } else {
                BinaryMetaSummary(meta = meta, canShare = canShare, onShare = onShare)
            }
        }
        ViewerKind.IMAGE -> {
            when (content) {
                is FileViewerContent.BinaryBytes -> {
                    ImagePreviewSection(
                        name = meta.name,
                        data = content.bytes,
                        isSanitizedSvg = false,
                        onOpenLightbox = { onOpenLightbox(galleryIndex) },
                    )
                }
                is FileViewerContent.LocalFilePayload -> {
                    ImagePreviewSection(
                        name = meta.name,
                        data = File(content.absolutePath),
                        isSanitizedSvg = false,
                        onOpenLightbox = { onOpenLightbox(galleryIndex) },
                    )
                }
                else -> NaraNote(title = "이미지를 불러오지 못했어요.")
            }
        }
        ViewerKind.SVG -> {
            when (content) {
                is FileViewerContent.BinaryBytes -> {
                    if (content.isSanitizedSvg) {
                        ImagePreviewSection(
                            name = meta.name,
                            data = content.bytes,
                            isSanitizedSvg = true,
                            onOpenLightbox = { onOpenLightbox(galleryIndex) },
                        )
                    } else {
                        SelectableCodeViewer(text = content.bytes.toString(Charsets.UTF_8))
                    }
                }
                is FileViewerContent.TextPayload -> {
                    SelectableCodeViewer(text = content.text)
                }
                else -> NaraNote(title = "SVG 이미지를 불러오지 못했어요.")
            }
        }
        ViewerKind.EXECUTABLE -> Unit
        ViewerKind.PDF -> {
            val local = content as? FileViewerContent.LocalFilePayload
            if (local == null) {
                NaraNote(title = "PDF 파일을 준비하지 못했어요.")
            } else {
                PdfRendererSection(file = File(local.absolutePath))
            }
        }
        ViewerKind.AUDIO -> {
            val local = content as? FileViewerContent.LocalFilePayload
            if (local == null) {
                NaraNote(title = "오디오 파일을 준비하지 못했어요.")
            } else {
                AudioPlayerSection(file = File(local.absolutePath), name = meta.name)
            }
        }
        ViewerKind.VIDEO -> {
            val local = content as? FileViewerContent.LocalFilePayload
            if (local == null) {
                NaraNote(title = "영상 파일을 준비하지 못했어요.")
            } else {
                VideoPlayerSection(file = File(local.absolutePath), name = meta.name)
            }
        }
        ViewerKind.BINARY -> {
            BinaryMetaSummary(meta = meta, canShare = canShare, onShare = onShare)
        }
    }
}

@Composable
private fun PreviewSourceToggleRow(
    contentMode: FileViewerContentMode,
    onContentModeChange: (FileViewerContentMode) -> Unit,
    extra: (@Composable () -> Unit)? = null,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FilterPill(
            label = "미리보기",
            selected = contentMode == FileViewerContentMode.PREVIEW,
            onClick = { onContentModeChange(FileViewerContentMode.PREVIEW) },
        )
        FilterPill(
            label = "소스",
            selected = contentMode == FileViewerContentMode.SOURCE,
            onClick = { onContentModeChange(FileViewerContentMode.SOURCE) },
        )
        extra?.invoke()
    }
}

@Composable
private fun HtmlViewerSection(
    sanitizedHtml: String?,
    isSanitizedHtml: Boolean,
    sourceText: String,
    contentMode: FileViewerContentMode,
    onContentModeChange: (FileViewerContentMode) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        PreviewSourceToggleRow(contentMode = contentMode, onContentModeChange = onContentModeChange)
        NaraNote(
            title = "스크립트와 외부 자료는 불러오지 않았어요",
            modifier = Modifier
                .padding(horizontal = AgentFlowSpacing.s3u)
                .testTag("nara-html-static-notice"),
        )
        if (contentMode == FileViewerContentMode.PREVIEW && isSanitizedHtml && sanitizedHtml != null) {
            val shape = RoundedCornerShape(AgentFlowRadius.lg)
            AndroidView(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = AgentFlowComponentSize.composerPanel)
                    .padding(horizontal = AgentFlowSpacing.s3u)
                    .clip(shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape)
                    .testTag("nara-html-isolated-webview"),
                factory = { ctx ->
                    WebView(ctx).apply {
                        settings.javaScriptEnabled = false
                        settings.allowFileAccess = false
                        settings.allowContentAccess = false
                        settings.blockNetworkLoads = true
                        settings.domStorageEnabled = false
                        settings.databaseEnabled = false
                        settings.setSupportMultipleWindows(false)
                        settings.javaScriptCanOpenWindowsAutomatically = false
                        settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                        settings.safeBrowsingEnabled = true
                        settings.cacheMode = WebSettings.LOAD_NO_CACHE
                        settings.setGeolocationEnabled(false)
                        settings.mediaPlaybackRequiresUserGesture = true
                        webViewClient = IsolatedStaticHtmlWebViewClient
                    }
                },
                update = { webView ->
                    if (webView.tag != sanitizedHtml) {
                        webView.tag = sanitizedHtml
                        webView.loadDataWithBaseURL(null, sanitizedHtml, "text/html", "UTF-8", null)
                    }
                },
                onRelease = { webView ->
                    webView.stopLoading()
                    webView.loadUrl("about:blank")
                    webView.clearHistory()
                    webView.clearCache(false)
                    webView.removeAllViews()
                    webView.destroy()
                },
            )
        } else {
            SelectableCodeViewer(text = sourceText)
        }
    }
}

private object IsolatedStaticHtmlWebViewClient : WebViewClient() {
    override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean = true

    override fun shouldInterceptRequest(
        view: WebView?,
        request: WebResourceRequest?,
    ): WebResourceResponse = WebResourceResponse(
        "text/plain",
        "UTF-8",
        403,
        "Forbidden",
        emptyMap(),
        ByteArrayInputStream(ByteArray(0)),
    )
}

@Composable
private fun MarkdownViewerSection(
    text: String,
    contentMode: FileViewerContentMode,
    onContentModeChange: (FileViewerContentMode) -> Unit,
) {
    val previewScroll = rememberScrollState()
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        PreviewSourceToggleRow(contentMode = contentMode, onContentModeChange = onContentModeChange)
        if (contentMode == FileViewerContentMode.PREVIEW) {
            SelectionContainer {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .verticalScroll(previewScroll)
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                ) {
                    MarkdownText(text = text)
                }
            }
        } else {
            SelectableCodeViewer(text = text)
        }
    }
}

@Composable
private fun CsvViewerSection(
    text: String,
    mimeType: String,
    contentMode: FileViewerContentMode,
    onContentModeChange: (FileViewerContentMode) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val delimiter = remember(mimeType) { CsvRfc4180Parser.delimiterForMimeType(mimeType) }
    val parsed = remember(text, delimiter) { CsvRfc4180Parser.parse(text, delimiter = delimiter) }
    val effectiveMode = if (parsed is CsvParseResult.LimitExceeded) FileViewerContentMode.SOURCE else contentMode
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        if (parsed is CsvParseResult.LimitExceeded) {
            NaraNote(
                title = parsed.reason,
                reason = "소스로 전환해 원문을 보여 드려요.",
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u),
                tone = NoticeTone.WARN,
            )
        } else {
            PreviewSourceToggleRow(contentMode = effectiveMode, onContentModeChange = onContentModeChange)
        }
        if (effectiveMode == FileViewerContentMode.PREVIEW && parsed is CsvParseResult.Parsed) {
            val table = parsed.table
            val columnCount = resolveTableColumnCount(table.headers.size, table.totalColumns, table.rows)
            val hScroll = rememberScrollState()
            val shape = RoundedCornerShape(AgentFlowRadius.md)
            val headerStyle = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold)
            val cellStyle = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace)
            val textMeasurer = rememberTextMeasurer()
            val density = LocalDensity.current
            val columnGap = AgentFlowSpacing.s3u
            val horizontalPadding = AgentFlowSpacing.s2u * 2
            val maxSafeDp = maxSafeHorizontalScrollWidthDp(density)
            val maxColumnWidth = maxTableColumnWidthDp(maxSafeDp, horizontalPadding)
            val columnLayout = remember(table, columnCount, headerStyle, cellStyle, density, maxColumnWidth) {
                computeTableColumnLayout(
                    headers = table.headers,
                    rows = table.rows,
                    headerStyle = headerStyle,
                    cellStyle = cellStyle,
                    textMeasurer = textMeasurer,
                    density = density,
                    maxColWidth = maxColumnWidth,
                    columnCount = columnCount,
                )
            }
            val columnWidths = columnLayout.widths
            val columnPages = remember(columnWidths, maxSafeDp, columnGap, horizontalPadding) {
                partitionTableColumnsIntoPages(
                    columnWidths = columnWidths,
                    maxPageWidth = maxSafeDp,
                    columnGap = columnGap,
                    horizontalPadding = horizontalPadding,
                )
            }
            var columnPageIndex by remember(columnPages) { mutableIntStateOf(0) }
            val safePageIndex = columnPageIndex.coerceIn(0, (columnPages.size - 1).coerceAtLeast(0))
            val visibleRange = columnPages.getOrNull(safePageIndex) ?: IntRange.EMPTY
            val visibleWidths = remember(columnWidths, visibleRange) {
                if (visibleRange.isEmpty()) emptyList() else columnWidths.subList(visibleRange.first, visibleRange.last + 1)
            }
            val totalTableWidth = computeTotalTableWidth(visibleWidths, columnGap, horizontalPadding)
            LaunchedEffect(safePageIndex, columnPages) {
                hScroll.scrollTo(0)
            }
            if (columnPages.size > 1) {
                TableColumnPagerRow(
                    visibleRange = visibleRange,
                    columnCount = columnCount,
                    pageIndex = safePageIndex,
                    pageCount = columnPages.size,
                    onPrevPage = { columnPageIndex = (safePageIndex - 1).coerceAtLeast(0) },
                    onNextPage = { columnPageIndex = (safePageIndex + 1).coerceAtMost(columnPages.size - 1) },
                )
            }
            BoxWithConstraints(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = false)
                    .padding(horizontal = AgentFlowSpacing.s3u)
                    .clip(shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape),
            ) {
                val tableWidth = clampScrollContentWidthDp(
                    desiredWidth = totalTableWidth,
                    minWidth = maxWidth,
                    density = density,
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(hScroll),
                ) {
                    LazyColumn(
                        modifier = Modifier
                            .width(tableWidth)
                            .testTag("nara-csv-table"),
                    ) {
                        item(key = "csv-header") {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(tokens.s1)
                                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                            ) {
                                visibleRange.forEach { colIdx ->
                                    val wrapsCell = colIdx in columnLayout.wrappedColumnIndices
                                    Text(
                                        text = table.headers.getOrElse(colIdx) { "" },
                                        style = headerStyle,
                                        color = tokens.fg,
                                        maxLines = if (wrapsCell) Int.MAX_VALUE else 1,
                                        softWrap = wrapsCell,
                                        overflow = if (wrapsCell) TextOverflow.Visible else TextOverflow.Clip,
                                        modifier = Modifier.width(columnWidths[colIdx]),
                                    )
                                }
                            }
                            HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                        }
                        itemsIndexed(table.rows, key = { idx, _ -> "csv-row-$idx" }) { _, row ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                            ) {
                                visibleRange.forEach { colIdx ->
                                    val wrapsCell = colIdx in columnLayout.wrappedColumnIndices
                                    Text(
                                        text = row.getOrElse(colIdx) { "" },
                                        style = cellStyle,
                                        color = tokens.fg2,
                                        maxLines = if (wrapsCell) Int.MAX_VALUE else 1,
                                        softWrap = wrapsCell,
                                        overflow = if (wrapsCell) TextOverflow.Visible else TextOverflow.Clip,
                                        modifier = Modifier.width(columnWidths[colIdx]),
                                    )
                                }
                            }
                            HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                        }
                    }
                }
            }
        } else {
            SelectableCodeViewer(text = text)
        }
    }
}

private data class FlattenedJsonNode(
    val pathKey: String,
    val label: String,
    val node: BoundedJsonNode,
    val depth: Int,
    val expandable: Boolean,
    val expanded: Boolean,
)

private fun flattenJsonTree(
    root: BoundedJsonNode,
    expandedPaths: Set<String>,
): List<FlattenedJsonNode> {
    val result = mutableListOf<FlattenedJsonNode>()
    fun visit(label: String, node: BoundedJsonNode, depth: Int, pathKey: String) {
        when (node) {
            is BoundedJsonNode.ObjectNode -> {
                val expanded = pathKey in expandedPaths
                result.add(FlattenedJsonNode(pathKey, label, node, depth, expandable = true, expanded = expanded))
                if (expanded) {
                    node.entries.forEachIndexed { idx, (key, child) ->
                        visit(key, child, depth + 1, "$pathKey.$idx:$key")
                    }
                }
            }
            is BoundedJsonNode.ArrayNode -> {
                val expanded = pathKey in expandedPaths
                result.add(FlattenedJsonNode(pathKey, label, node, depth, expandable = true, expanded = expanded))
                if (expanded) {
                    node.items.forEachIndexed { idx, child ->
                        visit("[$idx]", child, depth + 1, "$pathKey[$idx]")
                    }
                }
            }
            else -> {
                result.add(FlattenedJsonNode(pathKey, label, node, depth, expandable = false, expanded = false))
            }
        }
    }
    visit("root", root, 0, "root")
    return result
}

@Composable
private fun JsonViewerSection(
    text: String,
    contentMode: FileViewerContentMode,
    onContentModeChange: (FileViewerContentMode) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val parsed = remember(text) { BoundedJsonParser.parse(text) }
    var showTable by remember(text) { mutableStateOf(false) }
    var expandedPaths by remember(text) { mutableStateOf(setOf("root")) }
    val canShowPreview = parsed is BoundedJsonParseResult.Parsed
    val effectiveMode = if (!canShowPreview) FileViewerContentMode.SOURCE else contentMode

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        when (parsed) {
            is BoundedJsonParseResult.LimitExceeded -> {
                NaraNote(
                    title = parsed.reason,
                    reason = "소스로 전환해 원문을 보여 드려요.",
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u),
                    tone = NoticeTone.WARN,
                )
            }
            is BoundedJsonParseResult.Invalid -> {
                NaraNote(
                    title = parsed.message,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3u),
                    tone = NoticeTone.WARN,
                )
            }
            is BoundedJsonParseResult.Parsed -> {
                PreviewSourceToggleRow(
                    contentMode = effectiveMode,
                    onContentModeChange = onContentModeChange,
                    extra = if (parsed.tableProjection != null) {
                        {
                            FilterPill(
                                label = if (showTable) "트리" else "표",
                                selected = showTable,
                                onClick = { showTable = !showTable },
                            )
                        }
                    } else null,
                )
            }
        }

        if (effectiveMode == FileViewerContentMode.PREVIEW && parsed is BoundedJsonParseResult.Parsed) {
            val table = parsed.tableProjection
            if (showTable && table != null) {
                val hScroll = rememberScrollState()
                val shape = RoundedCornerShape(AgentFlowRadius.md)
                val headerStyle = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold)
                val cellStyle = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace)
                val textMeasurer = rememberTextMeasurer()
                val density = LocalDensity.current
                val columnGap = AgentFlowSpacing.s3u
                val horizontalPadding = AgentFlowSpacing.s2u * 2
                val maxSafeDp = maxSafeHorizontalScrollWidthDp(density)
                val maxColumnWidth = maxTableColumnWidthDp(maxSafeDp, horizontalPadding)
                val columnLayout = remember(table, headerStyle, cellStyle, density, maxColumnWidth) {
                    val rowLists = table.rows.map { row -> table.columns.map { col -> row[col].orEmpty() } }
                    computeTableColumnLayout(
                        headers = table.columns,
                        rows = rowLists,
                        headerStyle = headerStyle,
                        cellStyle = cellStyle,
                        textMeasurer = textMeasurer,
                        density = density,
                        maxColWidth = maxColumnWidth,
                    )
                }
                val columnWidths = columnLayout.widths
                val columnPages = remember(columnWidths, maxSafeDp, columnGap, horizontalPadding) {
                    partitionTableColumnsIntoPages(
                        columnWidths = columnWidths,
                        maxPageWidth = maxSafeDp,
                        columnGap = columnGap,
                        horizontalPadding = horizontalPadding,
                    )
                }
                var columnPageIndex by remember(columnPages) { mutableIntStateOf(0) }
                val safePageIndex = columnPageIndex.coerceIn(0, (columnPages.size - 1).coerceAtLeast(0))
                val visibleRange = columnPages.getOrNull(safePageIndex) ?: IntRange.EMPTY
                val visibleWidths = remember(columnWidths, visibleRange) {
                    if (visibleRange.isEmpty()) emptyList() else columnWidths.subList(visibleRange.first, visibleRange.last + 1)
                }
                val totalTableWidth = computeTotalTableWidth(visibleWidths, columnGap, horizontalPadding)
                LaunchedEffect(safePageIndex, columnPages) {
                    hScroll.scrollTo(0)
                }
                if (columnPages.size > 1) {
                    TableColumnPagerRow(
                        visibleRange = visibleRange,
                        columnCount = table.columns.size,
                        pageIndex = safePageIndex,
                        pageCount = columnPages.size,
                        onPrevPage = { columnPageIndex = (safePageIndex - 1).coerceAtLeast(0) },
                        onNextPage = { columnPageIndex = (safePageIndex + 1).coerceAtMost(columnPages.size - 1) },
                    )
                }
                BoxWithConstraints(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f, fill = false)
                        .padding(horizontal = AgentFlowSpacing.s3u)
                        .clip(shape)
                        .border(AgentFlowBorder.hairline, tokens.line, shape),
                ) {
                    val tableWidth = clampScrollContentWidthDp(
                        desiredWidth = totalTableWidth,
                        minWidth = maxWidth,
                        density = density,
                    )
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(hScroll),
                    ) {
                        LazyColumn(
                            modifier = Modifier
                                .width(tableWidth)
                                .testTag("nara-json-table"),
                        ) {
                            item(key = "json-table-header") {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(tokens.s1)
                                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                                ) {
                                    visibleRange.forEach { colIdx ->
                                        val wrapsCell = colIdx in columnLayout.wrappedColumnIndices
                                        Text(
                                            text = table.columns[colIdx],
                                            style = headerStyle,
                                            color = tokens.fg,
                                            maxLines = if (wrapsCell) Int.MAX_VALUE else 1,
                                            softWrap = wrapsCell,
                                            overflow = if (wrapsCell) TextOverflow.Visible else TextOverflow.Clip,
                                            modifier = Modifier.width(columnWidths[colIdx]),
                                        )
                                    }
                                }
                                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                            }
                            itemsIndexed(table.rows, key = { idx, _ -> "json-row-$idx" }) { _, row ->
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
                                ) {
                                    visibleRange.forEach { colIdx ->
                                        val wrapsCell = colIdx in columnLayout.wrappedColumnIndices
                                        Text(
                                            text = row[table.columns[colIdx]].orEmpty(),
                                            style = cellStyle,
                                            color = tokens.fg2,
                                            maxLines = if (wrapsCell) Int.MAX_VALUE else 1,
                                            softWrap = wrapsCell,
                                            overflow = if (wrapsCell) TextOverflow.Visible else TextOverflow.Clip,
                                            modifier = Modifier.width(columnWidths[colIdx]),
                                        )
                                    }
                                }
                                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                            }
                        }
                    }
                }
            } else {
                val flatNodes = remember(parsed.root, expandedPaths) {
                    flattenJsonTree(parsed.root, expandedPaths)
                }
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .weight(1f, fill = false)
                        .padding(horizontal = AgentFlowSpacing.s3u)
                        .testTag("nara-json-tree"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    items(flatNodes, key = { it.pathKey }) { entry ->
                        val indent = AgentFlowSpacing.s3u * entry.depth.coerceAtMost(8)
                        when (val node = entry.node) {
                            is BoundedJsonNode.ObjectNode -> {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(start = indent)
                                        .clickable(role = Role.Button) {
                                            expandedPaths = if (entry.expanded) {
                                                expandedPaths - entry.pathKey
                                            } else {
                                                expandedPaths + entry.pathKey
                                            }
                                        }
                                        .padding(vertical = AgentFlowSpacing.s0_5u),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                ) {
                                    Icon(
                                        imageVector = if (entry.expanded) Icons.Rounded.KeyboardArrowDown else Icons.Rounded.ChevronRight,
                                        contentDescription = null,
                                        tint = tokens.fg3,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                    )
                                    Text(
                                        text = "${entry.label} {${node.entries.size}}",
                                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                        color = tokens.fg,
                                    )
                                }
                            }
                            is BoundedJsonNode.ArrayNode -> {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(start = indent)
                                        .clickable(role = Role.Button) {
                                            expandedPaths = if (entry.expanded) {
                                                expandedPaths - entry.pathKey
                                            } else {
                                                expandedPaths + entry.pathKey
                                            }
                                        }
                                        .padding(vertical = AgentFlowSpacing.s0_5u),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                ) {
                                    Icon(
                                        imageVector = if (entry.expanded) Icons.Rounded.KeyboardArrowDown else Icons.Rounded.ChevronRight,
                                        contentDescription = null,
                                        tint = tokens.fg3,
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                    )
                                    Text(
                                        text = "${entry.label} [${node.items.size}]",
                                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                        color = tokens.fg,
                                    )
                                }
                            }
                            else -> {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(
                                            start = indent + AgentFlowSpacing.s4u,
                                            top = AgentFlowSpacing.s0_5u,
                                            bottom = AgentFlowSpacing.s0_5u,
                                        ),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                                ) {
                                    Text(
                                        text = "${entry.label}:",
                                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                        color = tokens.fg3,
                                    )
                                    Text(
                                        text = BoundedJsonParser.formatLeafOrSummary(node),
                                        style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                        color = tokens.fg,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        } else {
            SelectableCodeViewer(text = text)
        }
    }
}

@Composable
private fun SelectableCodeViewer(text: String) {
    val tokens = AgentFlowTokens.colors
    val lines = remember(text) { text.split('\n') }
    var searchOpen by remember { mutableStateOf(false) }
    var query by remember(text) { mutableStateOf("") }
    var matchCursor by remember(text, query) { mutableIntStateOf(0) }
    val useAsyncSearch = remember(text, lines) { shouldSearchCodeLinesAsync(lines, text.length) }
    val syncMatchingLines = remember(lines, query, useAsyncSearch) {
        if (query.isBlank() || useAsyncSearch) {
            emptyList()
        } else {
            findMatchingCodeLines(lines, query)
        }
    }
    var asyncMatchingLines by remember(lines, query) { mutableStateOf<List<Int>>(emptyList()) }
    LaunchedEffect(lines, query, useAsyncSearch) {
        if (query.isBlank() || !useAsyncSearch) {
            asyncMatchingLines = emptyList()
        } else {
            asyncMatchingLines = searchCodeLines(lines, query)
        }
    }
    val matchingLines = if (query.isBlank()) {
        emptyList()
    } else if (useAsyncSearch) {
        asyncMatchingLines
    } else {
        syncMatchingLines
    }
    val activeLine = matchingLines.getOrNull(matchCursor.coerceIn(0, (matchingLines.size - 1).coerceAtLeast(0)))

    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            if (searchOpen) {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = { Text("파일 내 찾기") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                if (matchingLines.isNotEmpty()) {
                    Text(
                        text = "${matchCursor + 1}/${matchingLines.size}",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                    IconButton(
                        onClick = {
                            matchCursor = if (matchCursor <= 0) matchingLines.size - 1 else matchCursor - 1
                        },
                        modifier = Modifier.size(AgentFlowComponentSize.controlMd),
                    ) {
                        Icon(Icons.Rounded.KeyboardArrowUp, contentDescription = "이전 일치", tint = tokens.fg2)
                    }
                    IconButton(
                        onClick = {
                            matchCursor = (matchCursor + 1) % matchingLines.size
                        },
                        modifier = Modifier.size(AgentFlowComponentSize.controlMd),
                    ) {
                        Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = "다음 일치", tint = tokens.fg2)
                    }
                }
                IconButton(
                    onClick = {
                        query = ""
                        searchOpen = false
                    },
                    modifier = Modifier.size(AgentFlowComponentSize.controlMd),
                ) {
                    Icon(Icons.Rounded.Close, contentDescription = "찾기 닫기", tint = tokens.fg2)
                }
            } else {
                Text(
                    text = "${lines.size}줄",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.weight(1f),
                )
                IconButton(
                    onClick = { searchOpen = true },
                    modifier = Modifier.size(AgentFlowComponentSize.controlMd),
                ) {
                    Icon(Icons.Rounded.Search, contentDescription = "찾기", tint = tokens.fg2)
                }
            }
        }

        val shape = RoundedCornerShape(AgentFlowRadius.md)
        val listState = rememberLazyListState()
        val hScroll = rememberScrollState()
        val codeStyle = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace)
        val textMeasurer = rememberTextMeasurer()
        val density = LocalDensity.current
        val measuredContentWidth = remember(lines, codeStyle, density) {
            val candidates = selectWidestLineCandidates(lines)
            val lineNumberSample = "${lines.size.coerceAtLeast(1)}".padStart(4)
            with(density) {
                val numberWidth = textMeasurer.measure(lineNumberSample, style = codeStyle, maxLines = 1, softWrap = false).size.width.toDp()
                val textWidth = candidates.maxOfOrNull { line ->
                    textMeasurer.measure(line, style = codeStyle, maxLines = 1, softWrap = false).size.width.toDp()
                } ?: 0.dp
                numberWidth + textWidth + AgentFlowSpacing.s2u * 3 + AgentFlowSpacing.s3u
            }
        }
        val maxSafeDp = maxSafeHorizontalScrollWidthDp(density)
        val wrapsUltraLongLines = measuredContentWidth > maxSafeDp
        LaunchedEffect(activeLine) {
            if (activeLine != null) {
                listState.animateScrollToItem(activeLine)
            }
        }
        SelectionContainer(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f, fill = false),
        ) {
            BoxWithConstraints(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s3u)
                    .clip(shape)
                    .background(tokens.sunk, shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape),
            ) {
                val contentWidth = clampScrollContentWidthDp(
                    desiredWidth = measuredContentWidth,
                    minWidth = maxWidth,
                    density = density,
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(hScroll),
                ) {
                    LazyColumn(
                        state = listState,
                        contentPadding = PaddingValues(vertical = AgentFlowSpacing.s2u),
                        modifier = Modifier
                            .width(contentWidth)
                            .testTag("nara-code-viewer-list"),
                    ) {
                        itemsIndexed(lines, key = { idx, _ -> idx }) { idx, line ->
                            val highlighted = activeLine == idx
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(if (highlighted) tokens.sel else tokens.sunk)
                                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s0_5u),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                Text(
                                    text = "${idx + 1}".padStart(4),
                                    style = codeStyle,
                                    color = tokens.fg4,
                                    softWrap = false,
                                )
                                Text(
                                    text = line,
                                    style = codeStyle,
                                    color = tokens.fg,
                                    softWrap = wrapsUltraLongLines,
                                    maxLines = if (wrapsUltraLongLines) Int.MAX_VALUE else 1,
                                    overflow = if (wrapsUltraLongLines) TextOverflow.Visible else TextOverflow.Clip,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ImagePreviewSection(
    name: String,
    data: Any,
    isSanitizedSvg: Boolean,
    onOpenLightbox: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    val loader = rememberIsolatedLocalImageLoader(allowSanitizedSvg = isSanitizedSvg)
    val request = remember(context, data) {
        ImageRequest.Builder(context)
            .data(data)
            .memoryCachePolicy(CachePolicy.DISABLED)
            .diskCachePolicy(CachePolicy.DISABLED)
            .networkCachePolicy(CachePolicy.DISABLED)
            .build()
    }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .clip(shape)
                .background(tokens.sunk, shape)
                .border(AgentFlowBorder.hairline, tokens.line, shape)
                .clickable(role = Role.Button, onClick = onOpenLightbox),
            contentAlignment = Alignment.Center,
        ) {
            AsyncImage(
                model = request,
                imageLoader = loader,
                contentDescription = name,
                contentScale = ContentScale.Fit,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        SecondaryActionButton(
            label = "크게 보기",
            onClick = onOpenLightbox,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun PdfRendererSection(file: File) {
    val tokens = AgentFlowTokens.colors
    var pageIndex by remember(file) { mutableIntStateOf(0) }
    var pageCount by remember(file) { mutableIntStateOf(0) }
    var bitmap by remember(file) { mutableStateOf<Bitmap?>(null) }
    var errorMessage by remember(file) { mutableStateOf<String?>(null) }

    LaunchedEffect(file, pageIndex) {
        val result = withContext(Dispatchers.IO) {
            renderPdfPageSafely(file, pageIndex, FileViewerLimits.MAX_PDF_EDGE_PX)
        }
        when (result) {
            is PdfPageRenderResult.Success -> {
                pageCount = result.pageCount
                bitmap = result.bitmap
                errorMessage = null
            }
            is PdfPageRenderResult.Failed -> {
                bitmap = null
                errorMessage = result.message
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (errorMessage != null) {
            NaraNote(title = errorMessage ?: "PDF를 열지 못했어요.", isError = true)
            return@Column
        }
        val currentBitmap = bitmap
        if (currentBitmap != null) {
            val shape = RoundedCornerShape(AgentFlowRadius.md)
            Image(
                bitmap = currentBitmap.asImageBitmap(),
                contentDescription = "PDF ${pageIndex + 1}쪽",
                contentScale = ContentScale.FillWidth,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(shape)
                    .background(tokens.bg, shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape),
            )
        } else {
            NaraNote(title = "페이지를 렌더링하고 있어요.")
        }
        if (pageCount > 0) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(
                    onClick = { pageIndex = (pageIndex - 1).coerceAtLeast(0) },
                    enabled = pageIndex > 0,
                    modifier = Modifier.size(AgentFlowComponentSize.controlMd),
                ) {
                    Icon(Icons.Rounded.ChevronLeft, contentDescription = "이전 쪽", tint = tokens.fg)
                }
                Text(
                    text = "${pageIndex + 1} / $pageCount",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg2,
                )
                IconButton(
                    onClick = { pageIndex = (pageIndex + 1).coerceAtMost(pageCount - 1) },
                    enabled = pageIndex < pageCount - 1,
                    modifier = Modifier.size(AgentFlowComponentSize.controlMd),
                ) {
                    Icon(Icons.Rounded.ChevronRight, contentDescription = "다음 쪽", tint = tokens.fg)
                }
            }
        }
    }
}

private sealed interface PdfPageRenderResult {
    data class Success(val bitmap: Bitmap, val pageCount: Int) : PdfPageRenderResult
    data class Failed(val message: String) : PdfPageRenderResult
}

private fun renderPdfPageSafely(
    file: File,
    requestedIndex: Int,
    maxEdgePx: Int,
): PdfPageRenderResult {
    var pfd: ParcelFileDescriptor? = null
    var renderer: PdfRenderer? = null
    var page: PdfRenderer.Page? = null
    return try {
        pfd = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        renderer = PdfRenderer(pfd)
        val count = renderer.pageCount
        if (count <= 0) {
            return PdfPageRenderResult.Failed("표시할 페이지가 없는 PDF예요.")
        }
        val safeIndex = requestedIndex.coerceIn(0, count - 1)
        page = renderer.openPage(safeIndex)
        val scale = minOf(
            maxEdgePx.toFloat() / page.width.coerceAtLeast(1).toFloat(),
            maxEdgePx.toFloat() / page.height.coerceAtLeast(1).toFloat(),
            2f,
        )
        val outWidth = (page.width * scale).toInt().coerceIn(1, maxEdgePx)
        val outHeight = (page.height * scale).toInt().coerceIn(1, maxEdgePx)
        val bitmap = Bitmap.createBitmap(outWidth, outHeight, Bitmap.Config.ARGB_8888)
        page.render(bitmap, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
        PdfPageRenderResult.Success(bitmap = bitmap, pageCount = count)
    } catch (_: SecurityException) {
        PdfPageRenderResult.Failed("암호로 보호된 PDF는 미리 볼 수 없어요.")
    } catch (_: Throwable) {
        PdfPageRenderResult.Failed("손상되었거나 지원하지 않는 PDF예요.")
    } finally {
        runCatching { page?.close() }
        runCatching { renderer?.close() }
        runCatching { pfd?.close() }
    }
}

@Composable
private fun AudioPlayerSection(file: File, name: String) {
    val tokens = AgentFlowTokens.colors
    var playing by remember(file.absolutePath) { mutableStateOf(false) }
    var prepared by remember(file.absolutePath) { mutableStateOf(false) }
    var positionMs by remember(file.absolutePath) { mutableIntStateOf(0) }
    var durationMs by remember(file.absolutePath) { mutableIntStateOf(0) }
    var errorMessage by remember(file.absolutePath) { mutableStateOf<String?>(null) }
    var player by remember(file.absolutePath) { mutableStateOf<MediaPlayer?>(null) }

    DisposableEffect(file.absolutePath) {
        var disposed = false
        var created: MediaPlayer? = null
        try {
            val mp = MediaPlayer()
            created = mp
            mp.setOnPreparedListener { readyPlayer ->
                if (!disposed) {
                    durationMs = runCatching { readyPlayer.duration.coerceAtLeast(0) }.getOrDefault(0)
                    prepared = true
                }
            }
            mp.setOnCompletionListener {
                if (!disposed) {
                    playing = false
                }
            }
            mp.setOnErrorListener { failedPlayer, _, _ ->
                runCatching { failedPlayer.reset() }
                runCatching { failedPlayer.release() }
                if (!disposed) {
                    player = null
                    prepared = false
                    playing = false
                    errorMessage = "이 오디오 형식을 재생할 수 없어요."
                }
                true
            }
            FileInputStream(file).use { fis ->
                mp.setDataSource(fis.fd)
            }
            mp.prepareAsync()
            player = mp
        } catch (_: Throwable) {
            runCatching { created?.release() }
            player = null
            prepared = false
            playing = false
            errorMessage = "이 오디오 형식을 재생할 수 없어요."
        }
        onDispose {
            disposed = true
            player = null
            prepared = false
            playing = false
            runCatching {
                created?.setOnPreparedListener(null)
                created?.setOnCompletionListener(null)
                created?.setOnErrorListener(null)
            }
            runCatching {
                if (created?.isPlaying == true) created.stop()
            }
            runCatching {
                created?.release()
            }
        }
    }

    LaunchedEffect(player, playing) {
        val active = player
        while (playing && active != null) {
            positionMs = runCatching { active.currentPosition }.getOrDefault(positionMs)
            delay(250L)
        }
    }

    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s4u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (errorMessage != null) {
            NaraNote(title = errorMessage ?: "재생할 수 없어요.", isError = true)
            return@Column
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            IconButton(
                enabled = prepared && player != null,
                onClick = {
                    val p = player ?: return@IconButton
                    if (playing) {
                        runCatching { p.pause() }
                        playing = false
                    } else {
                        val started = runCatching { p.start() }.isSuccess
                        if (started) {
                            playing = true
                        } else {
                            errorMessage = "이 오디오 형식을 재생할 수 없어요."
                        }
                    }
                },
                modifier = Modifier.size(AgentFlowComponentSize.controlMd),
            ) {
                Icon(
                    imageVector = if (playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                    contentDescription = if (playing) "일시정지" else "재생",
                    tint = tokens.fg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
            Text(
                text = name,
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
        Slider(
            value = positionMs.toFloat(),
            valueRange = 0f..durationMs.coerceAtLeast(1).toFloat(),
            enabled = prepared && player != null,
            onValueChange = { next ->
                positionMs = next.toInt()
                runCatching { player?.seekTo(positionMs) }
            },
        )
    }
}

@Composable
private fun VideoPlayerSection(file: File, name: String) {
    val tokens = AgentFlowTokens.colors
    var playing by remember(file.absolutePath) { mutableStateOf(false) }
    var errorMessage by remember(file.absolutePath) { mutableStateOf<String?>(null) }
    val videoRef = remember(file.absolutePath) { mutableStateListOf<VideoView>() }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (errorMessage != null) {
            NaraNote(title = errorMessage ?: "영상을 재생할 수 없어요.", isError = true)
            return@Column
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(16f / 9f)
                .clip(shape)
                .background(tokens.sunk, shape)
                .border(AgentFlowBorder.hairline, tokens.line, shape),
            contentAlignment = Alignment.Center,
        ) {
            key(file.absolutePath) {
                AndroidView(
                    modifier = Modifier.fillMaxSize(),
                    factory = { ctx ->
                        VideoView(ctx).apply {
                            setVideoPath(file.absolutePath)
                            setOnCompletionListener { playing = false }
                            setOnErrorListener { _, _, _ ->
                                playing = false
                                errorMessage = "이 영상 형식을 재생할 수 없어요."
                                true
                            }
                            videoRef.clear()
                            videoRef.add(this)
                        }
                    },
                    onRelease = { view ->
                        runCatching { view.stopPlayback() }
                        videoRef.remove(view)
                    },
                )
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            PrimaryActionButton(
                label = if (playing) "일시정지" else "재생",
                onClick = {
                    val view = videoRef.firstOrNull() ?: return@PrimaryActionButton
                    if (playing) {
                        runCatching { view.pause() }
                        playing = false
                    } else {
                        val started = runCatching { view.start() }.isSuccess
                        if (started) {
                            playing = true
                        } else {
                            errorMessage = "이 영상 형식을 재생할 수 없어요."
                        }
                    }
                },
            )
            Text(
                text = name,
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun BinaryMetaSummary(
    meta: FileMetaResponse,
    canShare: Boolean,
    onShare: (() -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s4u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(text = meta.name, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
        Text(
            text = "형식: ${meta.mimeType} · 크기: ${formatByteSize(meta.sizeBytes)}",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
        )
        Text(
            text = "이 형식은 앱 안에서 미리 볼 수 없어요.",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        if (canShare && onShare != null) {
            SecondaryActionButton(
                label = "공유하기",
                onClick = onShare,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

private fun iconForViewerKind(kind: ViewerKind): ImageVector = when (kind) {
    ViewerKind.IMAGE, ViewerKind.SVG -> Icons.Rounded.Image
    ViewerKind.MARKDOWN -> Icons.Rounded.Description
    ViewerKind.HTML, ViewerKind.CODE, ViewerKind.JSON, ViewerKind.CSV -> Icons.Rounded.Code
    ViewerKind.PDF -> Icons.Rounded.PictureAsPdf
    ViewerKind.AUDIO -> Icons.Rounded.AudioFile
    ViewerKind.VIDEO -> Icons.Rounded.VideoFile
    ViewerKind.BINARY, ViewerKind.EXECUTABLE, ViewerKind.UNKNOWN -> Icons.Rounded.InsertDriveFile
}

private fun formatByteSize(bytes: Long): String {
    if (bytes < 1024L) return "${bytes}B"
    val kb = bytes / 1024.0
    if (kb < 1024.0) return String.format("%.1fKB", kb)
    val mb = kb / 1024.0
    return String.format("%.1fMB", mb)
}

@Composable
private fun TableColumnPagerRow(
    visibleRange: IntRange,
    columnCount: Int,
    pageIndex: Int,
    pageCount: Int,
    onPrevPage: () -> Unit,
    onNextPage: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u)
            .testTag("nara-table-column-pager"),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(
            onClick = onPrevPage,
            enabled = pageIndex > 0,
            modifier = Modifier
                .size(AgentFlowComponentSize.controlMd)
                .testTag("nara-table-column-pager-prev"),
        ) {
            Icon(
                imageVector = Icons.Rounded.ChevronLeft,
                contentDescription = "이전 열 묶음",
                tint = if (pageIndex > 0) tokens.fg else tokens.fg4,
            )
        }
        Text(
            text = "${visibleRange.first + 1}–${visibleRange.last + 1} / $columnCount",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg2,
        )
        IconButton(
            onClick = onNextPage,
            enabled = pageIndex < pageCount - 1,
            modifier = Modifier
                .size(AgentFlowComponentSize.controlMd)
                .testTag("nara-table-column-pager-next"),
        ) {
            Icon(
                imageVector = Icons.Rounded.ChevronRight,
                contentDescription = "다음 열 묶음",
                tint = if (pageIndex < pageCount - 1) tokens.fg else tokens.fg4,
            )
        }
    }
}

const val MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_PX = 65_536
val MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP: Dp = 16_000.dp
const val DEFAULT_WIDTH_CANDIDATE_COUNT = 8
const val CODE_SEARCH_ASYNC_LINE_THRESHOLD = 500
const val CODE_SEARCH_ASYNC_CHAR_THRESHOLD = 32_768
private const val CODE_SEARCH_CANCEL_CHECK_INTERVAL = 64

fun shouldSearchCodeLinesAsync(
    lines: List<String>,
    textLength: Int? = null,
): Boolean {
    if (lines.size >= CODE_SEARCH_ASYNC_LINE_THRESHOLD) return true
    if (textLength != null) return textLength >= CODE_SEARCH_ASYNC_CHAR_THRESHOLD
    var totalChars = (lines.size - 1).coerceAtLeast(0).toLong()
    for (line in lines) {
        totalChars += line.length
        if (totalChars >= CODE_SEARCH_ASYNC_CHAR_THRESHOLD) return true
    }
    return false
}

fun findMatchingCodeLines(
    lines: List<String>,
    query: String,
    checkInterval: Int = CODE_SEARCH_CANCEL_CHECK_INTERVAL,
    onCancellationCheck: (() -> Unit)? = null,
): List<Int> {
    if (query.isBlank() || lines.isEmpty()) return emptyList()
    val step = checkInterval.coerceAtLeast(1)
    val matches = ArrayList<Int>()
    for (idx in lines.indices) {
        if (onCancellationCheck != null && idx % step == 0) {
            onCancellationCheck()
        }
        if (lines[idx].contains(query, ignoreCase = true)) {
            matches.add(idx)
        }
    }
    onCancellationCheck?.invoke()
    return matches
}

suspend fun searchCodeLines(
    lines: List<String>,
    query: String,
    dispatcher: CoroutineDispatcher = Dispatchers.Default,
    checkInterval: Int = CODE_SEARCH_CANCEL_CHECK_INTERVAL,
    onProgressCheck: (() -> Unit)? = null,
): List<Int> {
    if (query.isBlank() || lines.isEmpty()) return emptyList()
    return withContext(dispatcher) {
        val ctx = coroutineContext
        findMatchingCodeLines(
            lines = lines,
            query = query,
            checkInterval = checkInterval,
            onCancellationCheck = {
                onProgressCheck?.invoke()
                ctx.ensureActive()
            },
        )
    }
}

private fun maxSafeHorizontalScrollWidthDp(density: Density): Dp =
    with(density) { MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_PX.toDp() }
        .coerceAtMost(MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP)

fun clampScrollContentWidthDp(
    desiredWidth: Dp,
    minWidth: Dp,
    density: Density,
): Dp {
    val safeMin = if (minWidth.value.isFinite() && minWidth > 0.dp) minWidth else 0.dp
    val maxSafeDp = maxSafeHorizontalScrollWidthDp(density)
    val upperBound = maxOf(safeMin, maxSafeDp)
    if (desiredWidth.value.isNaN() || desiredWidth.value == Float.NEGATIVE_INFINITY) return safeMin
    if (desiredWidth.value == Float.POSITIVE_INFINITY) return upperBound
    return desiredWidth.coerceIn(safeMin, upperBound)
}

fun maxTableColumnWidthDp(
    maxPageWidth: Dp,
    horizontalPadding: Dp = 0.dp,
): Dp {
    val safePadding = coerceFinitePositiveDp(horizontalPadding)
    val safeLimit = if (maxPageWidth.value.isFinite() && maxPageWidth > 0.dp) {
        maxPageWidth
    } else {
        MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP
    }
    val available = safeLimit - safePadding
    return if (available >= 120.dp) available else available.coerceAtLeast(1.dp)
}

fun partitionTableColumnsIntoPages(
    columnWidths: List<Dp>,
    maxPageWidth: Dp,
    columnGap: Dp = 0.dp,
    horizontalPadding: Dp = 0.dp,
): List<IntRange> {
    if (columnWidths.isEmpty()) return emptyList()
    val safeGap = coerceFinitePositiveDp(columnGap)
    val safePadding = coerceFinitePositiveDp(horizontalPadding)
    val safeLimit = if (maxPageWidth.value.isFinite() && maxPageWidth > 0.dp) {
        maxPageWidth
    } else {
        MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP
    }
    val maxColWidth = maxTableColumnWidthDp(safeLimit, safePadding)
    val pages = mutableListOf<IntRange>()
    var start = 0
    while (start < columnWidths.size) {
        var end = start
        var currentWidth = safePadding + coerceFinitePositiveDp(columnWidths[start]).coerceAtMost(maxColWidth)
        while (end + 1 < columnWidths.size) {
            val nextColWidth = coerceFinitePositiveDp(columnWidths[end + 1]).coerceAtMost(maxColWidth)
            val nextWidth = currentWidth + safeGap + nextColWidth
            if (nextWidth <= safeLimit) {
                currentWidth = nextWidth
                end += 1
            } else {
                break
            }
        }
        pages.add(start..end)
        start = end + 1
    }
    return pages
}

private fun coerceFinitePositiveDp(value: Dp): Dp =
    if (value.value.isFinite() && value > 0.dp) value else 0.dp

fun resolveTableColumnCount(
    headersSize: Int,
    totalColumns: Int,
    rows: List<List<String>> = emptyList(),
): Int = maxOf(totalColumns, headersSize, rows.maxOfOrNull { it.size } ?: 0, 0)

fun selectWidestLineCandidates(
    lines: List<String>,
    maxCandidates: Int = DEFAULT_WIDTH_CANDIDATE_COUNT,
): List<String> = selectWidestCandidates(lines.asSequence(), maxCandidates)

private fun selectWidestCandidates(
    values: Sequence<String>,
    maxCandidates: Int = DEFAULT_WIDTH_CANDIDATE_COUNT,
): List<String> {
    if (maxCandidates <= 0) return emptyList()
    val top = mutableListOf<Pair<String, Int>>()
    val seen = HashSet<String>()
    var longestByLength: String? = null
    for (line in values) {
        if (longestByLength == null || line.length > longestByLength.length) {
            longestByLength = line
        }
        if (line in seen) continue
        val units = estimateDisplayWidthUnits(line)
        if (top.size < maxCandidates) {
            top.add(line to units)
            seen.add(line)
            if (top.size == maxCandidates) {
                top.sortBy { it.second }
            }
        } else if (units > top[0].second) {
            seen.remove(top[0].first)
            top[0] = line to units
            seen.add(line)
            top.sortBy { it.second }
        }
    }
    top.sortByDescending { it.second }
    val result = top.mapTo(ArrayList(top.size + 1)) { it.first }
    if (longestByLength != null && longestByLength !in result) {
        result.add(longestByLength)
    }
    return result
}

private fun estimateDisplayWidthUnits(text: String): Int {
    var units = 0
    for (ch in text) {
        units += when {
            ch == '\t' -> 4
            ch.code >= 0x1100 -> 2
            else -> 1
        }
    }
    return units
}

data class TableColumnLayout(
    val widths: List<Dp>,
    val wrappedColumnIndices: Set<Int>,
)

fun computeTableColumnLayout(
    headers: List<String>,
    rows: List<List<String>>,
    columnCount: Int = headers.size,
    minColWidth: Dp = 64.dp,
    trailingPadding: Dp = AgentFlowSpacing.s1u,
    maxColWidth: Dp = MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP,
    measureHeaderWidth: (String) -> Dp,
    measureCellWidth: (String) -> Dp,
): TableColumnLayout {
    val colCount = resolveTableColumnCount(headers.size, columnCount, rows)
    val safeMaxColWidth = coerceFinitePositiveDp(maxColWidth).coerceAtLeast(1.dp)
    val effectiveMin = minOf(minColWidth, safeMaxColWidth)
    val widths = ArrayList<Dp>(colCount)
    val wrapped = HashSet<Int>()
    for (colIdx in 0 until colCount) {
        val headerText = headers.getOrElse(colIdx) { "" }
        val cellCandidates = selectWidestCandidates(
            values = rows.asSequence().map { it.getOrNull(colIdx).orEmpty() },
        )
        val headerWidth = measureHeaderWidth(headerText)
        val cellWidth = cellCandidates.maxOfOrNull { measureCellWidth(it) } ?: 0.dp
        val rawWidth = maxOf(headerWidth, cellWidth, effectiveMin) + trailingPadding
        if (rawWidth > safeMaxColWidth) {
            wrapped.add(colIdx)
        }
        widths.add(rawWidth.coerceIn(effectiveMin, safeMaxColWidth))
    }
    return TableColumnLayout(widths = widths, wrappedColumnIndices = wrapped)
}

fun computeTableColumnWidths(
    headers: List<String>,
    rows: List<List<String>>,
    columnCount: Int = headers.size,
    minColWidth: Dp = 64.dp,
    trailingPadding: Dp = AgentFlowSpacing.s1u,
    maxColWidth: Dp = MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP,
    measureHeaderWidth: (String) -> Dp,
    measureCellWidth: (String) -> Dp,
): List<Dp> = computeTableColumnLayout(
    headers = headers,
    rows = rows,
    columnCount = columnCount,
    minColWidth = minColWidth,
    trailingPadding = trailingPadding,
    maxColWidth = maxColWidth,
    measureHeaderWidth = measureHeaderWidth,
    measureCellWidth = measureCellWidth,
).widths

private fun computeTableColumnLayout(
    headers: List<String>,
    rows: List<List<String>>,
    headerStyle: TextStyle,
    cellStyle: TextStyle,
    textMeasurer: TextMeasurer,
    density: Density,
    maxColWidth: Dp,
    columnCount: Int = headers.size,
): TableColumnLayout = computeTableColumnLayout(
    headers = headers,
    rows = rows,
    columnCount = columnCount,
    maxColWidth = maxColWidth,
    measureHeaderWidth = { text ->
        with(density) {
            textMeasurer.measure(text, style = headerStyle, maxLines = 1, softWrap = false).size.width.toDp()
        }
    },
    measureCellWidth = { text ->
        with(density) {
            textMeasurer.measure(text, style = cellStyle, maxLines = 1, softWrap = false).size.width.toDp()
        }
    },
)

fun computeTotalTableWidth(
    columnWidths: List<Dp>,
    columnGap: Dp = AgentFlowSpacing.s3u,
    horizontalPadding: Dp = AgentFlowSpacing.s2u * 2,
): Dp {
    if (columnWidths.isEmpty()) return coerceFinitePositiveDp(horizontalPadding)
    val sum = columnWidths.fold(0.dp) { acc, w -> acc + coerceFinitePositiveDp(w) }
    val gaps = coerceFinitePositiveDp(columnGap) * (columnWidths.size - 1).coerceAtLeast(0)
    return sum + gaps + coerceFinitePositiveDp(horizontalPadding)
}
