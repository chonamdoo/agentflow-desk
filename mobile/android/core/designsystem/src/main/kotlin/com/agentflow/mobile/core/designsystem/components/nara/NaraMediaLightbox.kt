package com.agentflow.mobile.core.designsystem.components.nara

import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.VideoFile
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import coil3.ImageLoader
import coil3.compose.AsyncImage
import coil3.intercept.Interceptor
import coil3.request.CachePolicy
import coil3.request.ImageRequest
import coil3.request.ImageResult
import coil3.serviceLoaderEnabled
import coil3.svg.SvgDecoder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.GalleryNavigation
import com.agentflow.mobile.core.model.ViewerKind
import com.agentflow.mobile.core.model.middleTruncateFilename
import java.io.File
import kotlinx.coroutines.launch

sealed interface NaraLightboxSource {
    data class LoadedBitmap(val bitmap: ImageBitmap) : NaraLightboxSource
    data class MemoryBytes(val bytes: ByteArray, val isSanitizedSvg: Boolean = false) : NaraLightboxSource {
        override fun equals(other: Any?): Boolean {
            if (this === other) return true
            if (other !is MemoryBytes) return false
            return isSanitizedSvg == other.isSanitizedSvg && bytes.contentEquals(other.bytes)
        }

        override fun hashCode(): Int {
            var result = bytes.contentHashCode()
            result = 31 * result + isSanitizedSvg.hashCode()
            return result
        }
    }

    data class VerifiedLocalFile(val file: File, val isSanitizedSvg: Boolean = false) : NaraLightboxSource
    data object Loading : NaraLightboxSource
    data class Failed(val message: String) : NaraLightboxSource
}

data class NaraLightboxItem(
    val id: String,
    val name: String,
    val viewerKind: ViewerKind = ViewerKind.IMAGE,
    val source: NaraLightboxSource,
)

@Composable
internal fun rememberIsolatedLocalImageLoader(allowSanitizedSvg: Boolean): ImageLoader {
    val context = LocalContext.current
    val loader = remember(context, allowSanitizedSvg) {
        ImageLoader.Builder(context)
            .serviceLoaderEnabled(false)
            .diskCache(null)
            .memoryCachePolicy(CachePolicy.DISABLED)
            .diskCachePolicy(CachePolicy.DISABLED)
            .networkCachePolicy(CachePolicy.DISABLED)
            .components {
                add(LocalOnlyCoilInterceptor)
                if (allowSanitizedSvg) {
                    add(SvgDecoder.Factory())
                }
            }
            .build()
    }
    DisposableEffect(loader) {
        onDispose {
            loader.shutdown()
        }
    }
    return loader
}

private object LocalOnlyCoilInterceptor : Interceptor {
    override suspend fun intercept(chain: Interceptor.Chain): ImageResult {
        val data = chain.request.data
        val allowed = data is ByteArray || data is File || (data is Uri && data.scheme == "file")
        if (!allowed) {
            throw IllegalStateException("원격 이미지 요청은 허용되지 않아요.")
        }
        return chain.proceed()
    }
}

@Composable
fun NaraMediaLightbox(
    items: List<NaraLightboxItem>,
    initialIndex: Int,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    onIndexChanged: (Int) -> Unit = {},
    onShare: ((NaraLightboxItem) -> Unit)? = null,
) {
    val stageBg = AgentFlowDarkColors.sunk
    val stageFg = AgentFlowDarkColors.fg
    val stageFgMuted = AgentFlowDarkColors.fg3
    val controlBg = AgentFlowDarkColors.s2
    val controlBorder = AgentFlowDarkColors.line

    val clampedInitial = GalleryNavigation.clampIndex(initialIndex, items.size)
    val pagerState = rememberPagerState(
        initialPage = clampedInitial,
        pageCount = { items.size.coerceAtLeast(1) },
    )
    val scope = rememberCoroutineScope()
    var activeZoom by remember { mutableFloatStateOf(FileViewerLimits.MIN_ZOOM) }
    val rasterLoader = rememberIsolatedLocalImageLoader(allowSanitizedSvg = false)
    val svgLoader = rememberIsolatedLocalImageLoader(allowSanitizedSvg = true)

    LocalNaraBackHandler.current?.invoke(true, onDismiss)

    LaunchedEffect(pagerState.currentPage, items.size) {
        if (items.isNotEmpty()) {
            onIndexChanged(GalleryNavigation.clampIndex(pagerState.currentPage, items.size))
        }
        activeZoom = FileViewerLimits.MIN_ZOOM
    }

    val currentIndex = GalleryNavigation.clampIndex(pagerState.currentPage, items.size)
    val currentItem = items.getOrNull(currentIndex)
    val canNavigate = GalleryNavigation.canNavigate(items.size)

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(stageBg)
            .safeDrawingPadding()
            .testTag("nara-part-overlay"),
    ) {
        if (items.isEmpty()) {
            Box(
                modifier = Modifier.fillMaxSize(),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "표시할 미디어가 없어요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = stageFgMuted,
                )
            }
        } else {
            HorizontalPager(
                state = pagerState,
                userScrollEnabled = GalleryNavigation.isPagerScrollEnabled(activeZoom),
                modifier = Modifier
                    .fillMaxSize()
                    .testTag("nara-lightbox-pager"),
            ) { page ->
                val item = items[page]
                LightboxZoomablePage(
                    item = item,
                    rasterLoader = rasterLoader,
                    svgLoader = svgLoader,
                    isActivePage = page == pagerState.currentPage,
                    onZoomChanged = { zoom ->
                        if (page == pagerState.currentPage) {
                            activeZoom = zoom
                        }
                    },
                )
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .align(Alignment.TopCenter)
                .background(stageBg.copy(alpha = 0.88f))
                .heightIn(min = AgentFlowComponentSize.controlMd)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
                .testTag("nara-lightbox-topbar"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            IconButton(
                onClick = onDismiss,
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlMd)
                    .semantics { contentDescription = "뒤로" },
            ) {
                Icon(
                    imageVector = DsIcons.Back,
                    contentDescription = null,
                    tint = stageFg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }

            Row(
                modifier = Modifier.weight(1f),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = currentItem?.let { middleTruncateFilename(it.name) } ?: "",
                    style = MaterialTheme.typography.titleMedium,
                    color = stageFg,
                    maxLines = 1,
                    overflow = TextOverflow.Clip,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (items.isNotEmpty()) {
                    Text(
                        text = GalleryNavigation.formatCounter(currentIndex, items.size),
                        style = MaterialTheme.typography.labelMedium,
                        color = stageFgMuted,
                        maxLines = 1,
                        modifier = Modifier.testTag("nara-lightbox-counter"),
                    )
                }
            }

            if (onShare != null && currentItem != null) {
                IconButton(
                    onClick = { onShare(currentItem) },
                    modifier = Modifier
                        .size(AgentFlowComponentSize.controlMd)
                        .semantics { contentDescription = "공유" },
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Share,
                        contentDescription = null,
                        tint = stageFg,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                }
            }
        }

        if (canNavigate) {
            val prevEnabled = currentIndex > 0
            val nextEnabled = currentIndex < items.size - 1
            if (prevEnabled) {
                IconButton(
                    onClick = {
                        val target = GalleryNavigation.prevIndex(currentIndex, items.size)
                        scope.launch { pagerState.animateScrollToPage(target) }
                    },
                    modifier = Modifier
                        .align(Alignment.CenterStart)
                        .padding(start = AgentFlowSpacing.s2u)
                        .size(AgentFlowComponentSize.controlMd)
                        .clip(CircleShape)
                        .background(controlBg.copy(alpha = 0.78f))
                        .border(AgentFlowBorder.hairline, controlBorder, CircleShape)
                        .testTag("nara-lightbox-prev"),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ChevronLeft,
                        contentDescription = "이전 파일",
                        tint = stageFg,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                }
            }
            if (nextEnabled) {
                IconButton(
                    onClick = {
                        val target = GalleryNavigation.nextIndex(currentIndex, items.size)
                        scope.launch { pagerState.animateScrollToPage(target) }
                    },
                    modifier = Modifier
                        .align(Alignment.CenterEnd)
                        .padding(end = AgentFlowSpacing.s2u)
                        .size(AgentFlowComponentSize.controlMd)
                        .clip(CircleShape)
                        .background(controlBg.copy(alpha = 0.78f))
                        .border(AgentFlowBorder.hairline, controlBorder, CircleShape)
                        .testTag("nara-lightbox-next"),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ChevronRight,
                        contentDescription = "다음 파일",
                        tint = stageFg,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                }
            }
        }
    }
}

@Composable
private fun LightboxZoomablePage(
    item: NaraLightboxItem,
    rasterLoader: ImageLoader,
    svgLoader: ImageLoader,
    isActivePage: Boolean,
    onZoomChanged: (Float) -> Unit,
) {
    val context = LocalContext.current
    var zoom by remember(item.id) { mutableFloatStateOf(FileViewerLimits.MIN_ZOOM) }
    var offset by remember(item.id) { mutableStateOf(Offset.Zero) }
    val stageFg = AgentFlowDarkColors.fg
    val stageFgMuted = AgentFlowDarkColors.fg3

    LaunchedEffect(isActivePage) {
        if (!isActivePage && zoom != FileViewerLimits.MIN_ZOOM) {
            zoom = FileViewerLimits.MIN_ZOOM
            offset = Offset.Zero
        }
    }

    LaunchedEffect(zoom) {
        onZoomChanged(zoom)
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .pointerInput(item.id) {
                detectTapGestures(
                    onDoubleTap = {
                        val nextZoom = if (zoom > FileViewerLimits.MIN_ZOOM) {
                            FileViewerLimits.MIN_ZOOM
                        } else {
                            FileViewerLimits.DOUBLE_TAP_ZOOM
                        }
                        zoom = GalleryNavigation.clampZoom(nextZoom)
                        if (GalleryNavigation.isPagerScrollEnabled(zoom)) {
                            offset = Offset.Zero
                        }
                    },
                )
            }
            .pointerInput(item.id) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    do {
                        val event = awaitPointerEvent()
                        val pressedCount = event.changes.count { it.pressed }
                        val isPinch = pressedCount >= 2
                        val isZoomed = zoom > FileViewerLimits.MIN_ZOOM
                        if (isPinch || isZoomed) {
                            val zoomChange = if (isPinch) event.calculateZoom() else 1f
                            val panChange = event.calculatePan()
                            val nextZoom = GalleryNavigation.clampZoom(zoom * zoomChange)
                            val stillZoomed = !GalleryNavigation.isPagerScrollEnabled(nextZoom)
                            zoom = nextZoom
                            offset = if (stillZoomed) {
                                val maxX = size.width * (nextZoom - 1f) / 2f
                                val maxY = size.height * (nextZoom - 1f) / 2f
                                Offset(
                                    x = (offset.x + panChange.x).coerceIn(-maxX, maxX),
                                    y = (offset.y + panChange.y).coerceIn(-maxY, maxY),
                                )
                            } else {
                                Offset.Zero
                            }
                            event.changes.forEach { change ->
                                if (change.positionChanged()) {
                                    change.consume()
                                }
                            }
                        }
                    } while (event.changes.any { it.pressed })
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        val transformModifier = Modifier
            .fillMaxSize()
            .graphicsLayer {
                scaleX = zoom
                scaleY = zoom
                translationX = offset.x
                translationY = offset.y
            }

        if (item.viewerKind == ViewerKind.VIDEO) {
            Column(
                modifier = Modifier
                    .padding(AgentFlowSpacing.s6u)
                    .clip(RoundedCornerShape(AgentFlowRadius.lg))
                    .background(AgentFlowDarkColors.s1)
                    .border(AgentFlowBorder.hairline, AgentFlowDarkColors.line, RoundedCornerShape(AgentFlowRadius.lg))
                    .padding(AgentFlowSpacing.s6u),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Icon(
                    imageVector = Icons.Rounded.VideoFile,
                    contentDescription = null,
                    tint = stageFg,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
                Text(
                    text = item.name,
                    style = MaterialTheme.typography.titleMedium,
                    color = stageFg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "영상은 파일 보기에서 재생해 주세요.",
                    style = MaterialTheme.typography.labelMedium,
                    color = stageFgMuted,
                )
            }
            return@Box
        }

        when (val source = item.source) {
            is NaraLightboxSource.LoadedBitmap -> {
                Image(
                    bitmap = source.bitmap,
                    contentDescription = item.name,
                    contentScale = ContentScale.Fit,
                    modifier = transformModifier,
                )
            }
            is NaraLightboxSource.MemoryBytes -> {
                val useSvg = item.viewerKind == ViewerKind.SVG && source.isSanitizedSvg
                val loader = if (useSvg) svgLoader else rasterLoader
                val request = remember(context, source) {
                    ImageRequest.Builder(context)
                        .data(source.bytes)
                        .memoryCachePolicy(CachePolicy.DISABLED)
                        .diskCachePolicy(CachePolicy.DISABLED)
                        .networkCachePolicy(CachePolicy.DISABLED)
                        .build()
                }
                AsyncImage(
                    model = request,
                    imageLoader = loader,
                    contentDescription = item.name,
                    contentScale = ContentScale.Fit,
                    modifier = transformModifier,
                )
            }
            is NaraLightboxSource.VerifiedLocalFile -> {
                val useSvg = item.viewerKind == ViewerKind.SVG && source.isSanitizedSvg
                val loader = if (useSvg) svgLoader else rasterLoader
                val request = remember(context, source) {
                    ImageRequest.Builder(context)
                        .data(source.file)
                        .memoryCachePolicy(CachePolicy.DISABLED)
                        .diskCachePolicy(CachePolicy.DISABLED)
                        .networkCachePolicy(CachePolicy.DISABLED)
                        .build()
                }
                AsyncImage(
                    model = request,
                    imageLoader = loader,
                    contentDescription = item.name,
                    contentScale = ContentScale.Fit,
                    modifier = transformModifier,
                )
            }
            NaraLightboxSource.Loading -> {
                Text(
                    text = "불러오는 중",
                    style = MaterialTheme.typography.bodyMedium,
                    color = stageFgMuted,
                )
            }
            is NaraLightboxSource.Failed -> {
                Text(
                    text = source.message,
                    style = MaterialTheme.typography.bodyMedium,
                    color = stageFgMuted,
                    modifier = Modifier.padding(AgentFlowSpacing.s4u),
                )
            }
        }
    }
}
