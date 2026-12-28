package com.agentflow.mobile.fileviewer

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.FileProvider
import com.agentflow.mobile.core.model.ExecutableApprovalKey
import com.agentflow.mobile.core.model.FileMetaResponse
import com.agentflow.mobile.core.model.FileViewerContent
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.FileViewerRequestKey
import com.agentflow.mobile.core.model.FileViewerState
import com.agentflow.mobile.core.model.FileViewerStateReducer
import com.agentflow.mobile.core.model.GalleryResponse
import com.agentflow.mobile.core.model.ViewerKind
import com.agentflow.mobile.core.network.api.FileViewerClient
import com.agentflow.mobile.core.network.api.FileViewerHttpResult
import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class FileViewerTempStore(
    cacheDir: File,
    private val clockMs: () -> Long = System::currentTimeMillis,
) {
    val internalRoot: File = File(cacheDir, INTERNAL_DIR_NAME)
    val shareRoot: File = File(cacheDir, SHARE_DIR_NAME)

    fun viewerInternalDir(viewerId: String): File =
        File(internalRoot, viewerDirKey(viewerId))

    fun createInternalTempFile(fileName: String, viewerId: String? = null): File {
        val baseRoot = if (viewerId.isNullOrBlank()) internalRoot else viewerInternalDir(viewerId)
        val bucket = createRandomBucket(baseRoot)
        return File(bucket, sanitizeFileName(fileName))
    }

    fun writeInternalBytes(fileName: String, bytes: ByteArray, viewerId: String? = null): File {
        val target = createInternalTempFile(fileName, viewerId)
        target.writeBytes(bytes)
        return target
    }

    fun createShareCopy(fileName: String, bytes: ByteArray): File {
        val bucket = createRandomBucket(shareRoot)
        val target = File(bucket, sanitizeFileName(fileName))
        target.writeBytes(bytes)
        return target
    }

    fun copyToShare(sourceFile: File, fileName: String): File {
        val bucket = createRandomBucket(shareRoot)
        val target = File(bucket, sanitizeFileName(fileName))
        sourceFile.inputStream().use { input ->
            FileOutputStream(target).use { output ->
                input.copyTo(output)
            }
        }
        return target
    }

    fun isInsideInternalDir(file: File): Boolean = isStrictlyInside(file, internalRoot)

    fun isInsideShareDir(file: File): Boolean = isStrictlyInside(file, shareRoot)

    fun deleteEntry(file: File) {
        if (!isStrictlyInside(file, internalRoot) && !isStrictlyInside(file, shareRoot)) return
        val parent = file.parentFile
        file.delete()
        if (parent != null && isStrictlyInside(parent, internalRoot) && parent.listFiles().isNullOrEmpty()) {
            val grandParent = parent.parentFile
            parent.delete()
            if (grandParent != null && isStrictlyInside(grandParent, internalRoot) && grandParent.listFiles().isNullOrEmpty()) {
                grandParent.delete()
            }
        } else if (parent != null && isStrictlyInside(parent, shareRoot) && parent.listFiles().isNullOrEmpty()) {
            parent.delete()
        }
    }

    fun deleteShareBucket(shareFile: File) {
        val parent = shareFile.parentFile ?: return
        if (isStrictlyInside(parent, shareRoot)) {
            parent.deleteRecursively()
        } else if (isStrictlyInside(shareFile, shareRoot)) {
            shareFile.delete()
        }
    }

    fun clearViewerInternalDir(viewerId: String) {
        if (viewerId.isBlank()) return
        val dir = viewerInternalDir(viewerId)
        if (isStrictlyInside(dir, internalRoot) && dir.exists()) {
            dir.deleteRecursively()
        }
    }

    fun clearInternalDir() {
        if (internalRoot.exists()) {
            internalRoot.deleteRecursively()
        }
    }

    fun sweepStale(
        maxAgeMs: Long = FileViewerLimits.STALE_TEMP_TTL_MS,
        onStartup: Boolean = false,
    ): Int {
        val cutoff = clockMs() - maxAgeMs
        var removed = 0
        for (root in listOf(internalRoot, shareRoot)) {
            val children = root.listFiles() ?: continue
            for (child in children) {
                if (onStartup) {
                    if (child.deleteRecursively()) {
                        removed += 1
                    }
                } else {
                    removed += sweepEntry(child, cutoff)
                }
            }
        }
        return removed
    }

    private fun sweepEntry(entry: File, cutoff: Long): Int {
        if (!entry.isDirectory) {
            return if (entry.lastModified() < cutoff && entry.delete()) 1 else 0
        }
        val children = entry.listFiles() ?: return 0
        val hasNestedDirs = children.any { it.isDirectory }
        if (hasNestedDirs) {
            var removed = 0
            for (child in children) {
                removed += sweepEntry(child, cutoff)
            }
            if (entry.listFiles().isNullOrEmpty() && entry.lastModified() < cutoff) {
                entry.delete()
            }
            return removed
        }
        return if (entry.lastModified() < cutoff && entry.deleteRecursively()) 1 else 0
    }

    private fun createRandomBucket(root: File): File {
        val bucket = File(root, UUID.randomUUID().toString())
        bucket.mkdirs()
        return bucket
    }

    private fun viewerDirKey(viewerId: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(viewerId.toByteArray(Charsets.UTF_8))
        val hex = StringBuilder(32)
        for (idx in 0 until 16) {
            val value = digest[idx].toInt() and 0xFF
            hex.append(HEX_CHARS[value ushr 4])
            hex.append(HEX_CHARS[value and 0x0F])
        }
        return "v-$hex"
    }

    private fun isStrictlyInside(candidate: File, root: File): Boolean {
        return runCatching {
            val rootCanonical = root.canonicalPath.trimEnd(File.separatorChar) + File.separatorChar
            val targetCanonical = candidate.canonicalPath
            targetCanonical.startsWith(rootCanonical)
        }.getOrDefault(false)
    }

    companion object {
        const val INTERNAL_DIR_NAME = "viewer_internal"
        const val SHARE_DIR_NAME = "preview"
        private const val HEX_CHARS = "0123456789abcdef"

        fun sanitizeFileName(raw: String): String {
            val base = raw.substringAfterLast('/').substringAfterLast('\\')
            val cleaned = buildString(base.length) {
                for (ch in base) {
                    val isBidi = ch in '\u202A'..'\u202E' || ch in '\u2066'..'\u2069' || ch == '\u200E' || ch == '\u200F'
                    val isUnsafe = ch.code < 0x20 || ch == '\u007F' || ch == '/' || ch == '\\' || ch == ':' || ch == '\u0000'
                    if (!isBidi && !isUnsafe) {
                        append(ch)
                    }
                }
            }.trim().trim('.')
            if (cleaned.isEmpty() || cleaned == "." || cleaned == "..") return "file"
            return cleaned.take(128)
        }
    }
}

object FileViewerShareHelper {
    const val READ_ONLY_SHARE_FLAGS: Int = Intent.FLAG_GRANT_READ_URI_PERMISSION
    private const val FORBIDDEN_FLAGS_MASK: Int =
        Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
            Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or
            Intent.FLAG_GRANT_PREFIX_URI_PERMISSION

    fun isDirectOpenAllowed(viewerKind: ViewerKind, isExecutable: Boolean): Boolean =
        !isExecutable &&
            viewerKind != ViewerKind.HTML &&
            viewerKind != ViewerKind.SVG &&
            viewerKind != ViewerKind.EXECUTABLE

    fun buildReadOnlySendIntent(
        uri: Uri,
        mimeType: String,
        displayName: String,
        viewerKind: ViewerKind,
        isExecutable: Boolean,
    ): Intent? {
        if (isExecutable || viewerKind == ViewerKind.EXECUTABLE) return null
        val safeMime = when {
            viewerKind == ViewerKind.HTML || viewerKind == ViewerKind.SVG -> "application/octet-stream"
            mimeType.isBlank() -> "application/octet-stream"
            else -> mimeType
        }
        val baseIntent = Intent(Intent.ACTION_SEND).apply {
            type = safeMime
            putExtra(Intent.EXTRA_STREAM, uri)
            putExtra(Intent.EXTRA_TITLE, FileViewerTempStore.sanitizeFileName(displayName))
            clipData = ClipData.newRawUri(FileViewerTempStore.sanitizeFileName(displayName), uri)
            addFlags(READ_ONLY_SHARE_FLAGS)
        }
        if ((baseIntent.flags and FORBIDDEN_FLAGS_MASK) != 0) return null
        return Intent.createChooser(baseIntent, FileViewerTempStore.sanitizeFileName(displayName)).apply {
            addFlags(READ_ONLY_SHARE_FLAGS)
        }
    }

    fun createReadOnlyShareIntent(
        context: Context,
        tempStore: FileViewerTempStore,
        shareFile: File,
        mimeType: String,
        viewerKind: ViewerKind,
        isExecutable: Boolean,
    ): Pair<Intent, Uri>? {
        if (!tempStore.isInsideShareDir(shareFile)) return null
        val uri = FileProvider.getUriForFile(
            context,
            "${context.packageName}.fileprovider",
            shareFile,
        )
        val intent = buildReadOnlySendIntent(
            uri = uri,
            mimeType = mimeType,
            displayName = shareFile.name,
            viewerKind = viewerKind,
            isExecutable = isExecutable,
        ) ?: return null
        return intent to uri
    }

    fun revokeShareCopy(
        context: Context,
        tempStore: FileViewerTempStore,
        uri: Uri?,
        shareFile: File?,
    ) {
        if (uri != null) {
            runCatching {
                context.revokeUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        }
        if (shareFile != null) {
            tempStore.deleteShareBucket(shareFile)
        }
    }

    fun revokeAndCleanup(
        context: Context,
        tempStore: FileViewerTempStore,
        uri: Uri?,
        shareFile: File?,
    ) {
        revokeShareCopy(context, tempStore, uri, shareFile)
    }
}

class FileViewerController(
    private val projectId: String,
    private val client: FileViewerClient,
    private val tempStore: FileViewerTempStore,
    private val scope: CoroutineScope,
    viewerId: String = "viewer-${UUID.randomUUID()}",
    canShare: Boolean = true,
    private val onRevokeShare: ((Uri?, File?) -> Unit)? = null,
) {
    private val mutableState = MutableStateFlow(
        FileViewerState(
            viewerId = viewerId,
            canShare = canShare,
        ),
    )
    val state: StateFlow<FileViewerState> = mutableState.asStateFlow()

    private var activeLoadJob: Job? = null
    private var activeGalleryJob: Job? = null
    private val galleryStateLock = Any()
    private val galleryGeneration = AtomicLong(0L)
    private val shareCopiesLock = Any()
    private val activeShareCopies = mutableListOf<Pair<Uri?, File>>()

    init {
        tempStore.sweepStale()
    }

    fun registerShareCopy(uri: Uri?, shareFile: File) {
        val stale = synchronized(shareCopiesLock) {
            val entry = uri to shareFile
            val previous = activeShareCopies.filter { it != entry }
            activeShareCopies.removeAll(previous.toSet())
            if (entry !in activeShareCopies) {
                activeShareCopies.add(entry)
            }
            previous
        }
        for ((oldUri, oldFile) in stale) {
            runCatching { onRevokeShare?.invoke(oldUri, oldFile) }
            if (oldFile != shareFile) {
                tempStore.deleteShareBucket(oldFile)
            }
        }
    }

    fun revokeShareCopy() {
        val copies = synchronized(shareCopiesLock) {
            val snapshot = activeShareCopies.toList()
            activeShareCopies.clear()
            snapshot
        }
        for ((uri, file) in copies) {
            runCatching { onRevokeShare?.invoke(uri, file) }
            tempStore.deleteShareBucket(file)
        }
    }

    internal fun currentGalleryGeneration(): Long = synchronized(galleryStateLock) {
        galleryGeneration.get()
    }

    internal fun applyGalleryIfCurrent(capturedGalleryGen: Long, gallery: GalleryResponse) {
        synchronized(galleryStateLock) {
            val currentGen = galleryGeneration.get()
            mutableState.update { current ->
                FileViewerStateReducer.applyGallery(
                    state = current,
                    gallery = gallery,
                    capturedGalleryGeneration = capturedGalleryGen,
                    currentGalleryGeneration = currentGen,
                )
            }
        }
    }

    private fun handleGalleryForbiddenIfCurrent(capturedGalleryGen: Long) {
        val jobsToCancel = synchronized(galleryStateLock) {
            if (capturedGalleryGen != galleryGeneration.get()) {
                null
            } else {
                galleryGeneration.incrementAndGet()
                val loadJob = activeLoadJob
                activeLoadJob = null
                val galleryJob = activeGalleryJob
                activeGalleryJob = null
                revokeShareCopy()
                tempStore.clearViewerInternalDir(mutableState.value.viewerId)
                mutableState.update { FileViewerStateReducer.applyGalleryForbidden(it) }
                loadJob to galleryJob
            }
        }
        jobsToCancel?.let { (loadJob, galleryJob) ->
            loadJob?.cancel()
            galleryJob?.cancel()
        }
    }

    fun loadGallery(dir: String = "") {
        tempStore.sweepStale()
        val previousGalleryJob: Job?
        val newJob: Job
        synchronized(galleryStateLock) {
            previousGalleryJob = activeGalleryJob
            val capturedGalleryGen = galleryGeneration.incrementAndGet()
            newJob = scope.launch(start = CoroutineStart.LAZY) {
                when (val res = client.fetchGallery(projectId, dir)) {
                    is FileViewerHttpResult.Success -> {
                        if (isActive) {
                            applyGalleryIfCurrent(capturedGalleryGen, res.value)
                        }
                    }
                    is FileViewerHttpResult.Forbidden -> {
                        if (isActive) {
                            handleGalleryForbiddenIfCurrent(capturedGalleryGen)
                        }
                    }
                    else -> Unit
                }
            }
            activeGalleryJob = newJob
        }
        previousGalleryJob?.cancel()
        newJob.start()
    }

    fun openFile(path: String) {
        tempStore.sweepStale()
        val previousLoadJob: Job?
        val newJob: Job
        synchronized(galleryStateLock) {
            previousLoadJob = activeLoadJob
            galleryGeneration.incrementAndGet()
            var requestKey: FileViewerRequestKey? = null
            mutableState.update { current ->
                val (next, key) = FileViewerStateReducer.beginSelection(current, path)
                requestKey = key
                next
            }
            val activeKey = requestKey!!
            newJob = scope.launch(start = CoroutineStart.LAZY) {
                when (val metaRes = client.fetchMeta(projectId, path)) {
                    is FileViewerHttpResult.Success -> {
                        val meta = metaRes.value
                        mutableState.update { FileViewerStateReducer.applyMeta(it, activeKey, meta) }
                        val approvalKey = ExecutableApprovalKey(meta.path, meta.etag)
                        val current = mutableState.value
                        if (!FileViewerStateReducer.isCurrent(current, activeKey)) return@launch
                        if (meta.isExecutableFile && approvalKey !in current.approvedExecutables) return@launch
                        fetchContentForMeta(activeKey.copy(etag = meta.etag), meta)
                    }
                    else -> handleNonSuccessResult(activeKey, metaRes)
                }
            }
            activeLoadJob = newJob
        }
        previousLoadJob?.cancel()
        newJob.start()
    }

    fun confirmExecutableRead(key: ExecutableApprovalKey) {
        val previousLoadJob: Job?
        val newJob: Job
        synchronized(galleryStateLock) {
            val current = mutableState.value
            val meta = current.meta ?: return
            if (meta.path != key.path || meta.etag != key.etag) return
            val updated = FileViewerStateReducer.approveExecutable(current, key)
            mutableState.value = updated
            val reqKey = FileViewerRequestKey(
                viewerId = updated.viewerId,
                generation = updated.activeGeneration,
                path = meta.path,
                etag = meta.etag,
            )
            previousLoadJob = activeLoadJob
            newJob = scope.launch(start = CoroutineStart.LAZY) {
                fetchContentForMeta(reqKey, meta)
            }
            activeLoadJob = newJob
        }
        previousLoadJob?.cancel()
        newJob.start()
    }

    fun reloadCurrent() {
        val path = mutableState.value.activePath ?: return
        openFile(path)
    }

    fun dispose() {
        val jobsToCancel = synchronized(galleryStateLock) {
            val loadJob = activeLoadJob
            activeLoadJob = null
            val galleryJob = activeGalleryJob
            activeGalleryJob = null
            galleryGeneration.incrementAndGet()
            revokeShareCopy()
            tempStore.clearViewerInternalDir(mutableState.value.viewerId)
            mutableState.update { FileViewerStateReducer.wipeOnClose(it) }
            loadJob to galleryJob
        }
        jobsToCancel.first?.cancel()
        jobsToCancel.second?.cancel()
        tempStore.sweepStale()
    }

    private fun handleNonSuccessResult(
        requestKey: FileViewerRequestKey,
        result: FileViewerHttpResult<*>,
    ) {
        when (result) {
            is FileViewerHttpResult.Forbidden -> {
                val jobsToCancel = synchronized(galleryStateLock) {
                    if (!FileViewerStateReducer.isCurrent(mutableState.value, requestKey)) {
                        null
                    } else {
                        galleryGeneration.incrementAndGet()
                        val galleryJob = activeGalleryJob
                        activeGalleryJob = null
                        val loadJob = activeLoadJob
                        activeLoadJob = null
                        revokeShareCopy()
                        tempStore.clearViewerInternalDir(mutableState.value.viewerId)
                        mutableState.update { FileViewerStateReducer.applyForbidden(it, requestKey) }
                        loadJob to galleryJob
                    }
                }
                jobsToCancel?.let { (loadJob, galleryJob) ->
                    galleryJob?.cancel()
                    loadJob?.cancel()
                }
            }
            is FileViewerHttpResult.Conflict -> {
                mutableState.update { FileViewerStateReducer.applyConflictOrMismatch(it, requestKey, result.message) }
            }
            is FileViewerHttpResult.TooLarge -> {
                mutableState.update { FileViewerStateReducer.applyTooLarge(it, requestKey) }
            }
            is FileViewerHttpResult.Unsupported -> {
                mutableState.update { FileViewerStateReducer.applyUnsupported(it, requestKey) }
            }
            is FileViewerHttpResult.NotFound -> {
                mutableState.update { FileViewerStateReducer.applyFailure(it, requestKey, "파일을 찾지 못했어요.") }
            }
            is FileViewerHttpResult.Failed -> {
                mutableState.update { FileViewerStateReducer.applyFailure(it, requestKey, result.message) }
            }
            is FileViewerHttpResult.Success -> Unit
        }
    }

    private suspend fun fetchContentForMeta(
        requestKey: FileViewerRequestKey,
        meta: FileMetaResponse,
    ) {
        val maxBytes = meta.maxPreviewBytes.takeIf { it > 0L } ?: FileViewerLimits.MAX_TEXT_PREVIEW_BYTES
        if (meta.isExecutableFile) {
            if (meta.sizeBytes > FileViewerLimits.MAX_TEXT_PREVIEW_BYTES) {
                mutableState.update {
                    FileViewerStateReducer.applyContent(it, requestKey, FileViewerContent.None)
                }
                return
            }
            val execMaxBytes = minOf(maxBytes, FileViewerLimits.MAX_TEXT_PREVIEW_BYTES)
            when (val rawRes = client.fetchRawBytes(projectId, meta.path, meta.etag, execMaxBytes)) {
                is FileViewerHttpResult.Success -> {
                    val decoded = decodeStrictUtf8TextOrNull(rawRes.value.bytes)
                    val content = if (decoded != null) {
                        FileViewerContent.TextPayload(text = decoded)
                    } else {
                        FileViewerContent.None
                    }
                    mutableState.update {
                        FileViewerStateReducer.applyContent(it, requestKey, content)
                    }
                }
                is FileViewerHttpResult.TooLarge -> {
                    mutableState.update {
                        FileViewerStateReducer.applyContent(it, requestKey, FileViewerContent.None)
                    }
                }
                else -> handleNonSuccessResult(requestKey, rawRes)
            }
            return
        }

        when (meta.viewerKind) {
            ViewerKind.HTML -> {
                val htmlMaxBytes = minOf(maxBytes, FileViewerLimits.MAX_TEXT_PREVIEW_BYTES)
                val previewRes = client.fetchPreview(
                    projectId = projectId,
                    relativePath = meta.path,
                    expectedEtag = meta.etag,
                    maxBytes = htmlMaxBytes,
                    expectedContentType = "text/html",
                )
                if (previewRes !is FileViewerHttpResult.Success) {
                    handleNonSuccessResult(requestKey, previewRes)
                    return
                }
                val rawRes = client.fetchRawBytes(projectId, meta.path, meta.etag, htmlMaxBytes)
                when (rawRes) {
                    is FileViewerHttpResult.Success -> {
                        val safeHtml = previewRes.value.bytes.toString(Charsets.UTF_8)
                        val sourceText = rawRes.value.bytes.toString(Charsets.UTF_8)
                        mutableState.update {
                            FileViewerStateReducer.applyContent(
                                it,
                                requestKey,
                                FileViewerContent.TextPayload(
                                    text = sourceText,
                                    sanitizedPreview = safeHtml,
                                    isSanitizedHtml = true,
                                ),
                            )
                        }
                    }
                    else -> handleNonSuccessResult(requestKey, rawRes)
                }
            }
            ViewerKind.SVG -> {
                val svgMaxBytes = minOf(maxBytes, FileViewerLimits.MAX_SVG_PREVIEW_BYTES)
                when (
                    val previewRes = client.fetchPreview(
                        projectId = projectId,
                        relativePath = meta.path,
                        expectedEtag = meta.etag,
                        maxBytes = svgMaxBytes,
                        expectedContentType = "image/svg+xml",
                    )
                ) {
                    is FileViewerHttpResult.Success -> {
                        mutableState.update {
                            FileViewerStateReducer.applyContent(
                                it,
                                requestKey,
                                FileViewerContent.BinaryBytes(
                                    bytes = previewRes.value.bytes,
                                    mimeType = "image/svg+xml",
                                    isSanitizedSvg = true,
                                ),
                            )
                        }
                    }
                    else -> handleNonSuccessResult(requestKey, previewRes)
                }
            }
            ViewerKind.IMAGE -> {
                when (val rawRes = client.fetchRawBytes(projectId, meta.path, meta.etag, maxBytes)) {
                    is FileViewerHttpResult.Success -> {
                        mutableState.update {
                            FileViewerStateReducer.applyContent(
                                it,
                                requestKey,
                                FileViewerContent.BinaryBytes(
                                    bytes = rawRes.value.bytes,
                                    mimeType = meta.mimeType,
                                    isSanitizedSvg = false,
                                ),
                            )
                        }
                    }
                    else -> handleNonSuccessResult(requestKey, rawRes)
                }
            }
            ViewerKind.PDF, ViewerKind.AUDIO, ViewerKind.VIDEO -> {
                val viewerId = mutableState.value.viewerId
                val targetFile = withContext(Dispatchers.IO) {
                    tempStore.createInternalTempFile(meta.name, viewerId)
                }
                var keepFile = false
                try {
                    val streamResult = withContext(Dispatchers.IO) {
                        FileOutputStream(targetFile).use { output ->
                            client.fetchRawToStream(projectId, meta.path, meta.etag, maxBytes, output)
                        }
                    }
                    when (streamResult) {
                        is FileViewerHttpResult.Success -> {
                            mutableState.update { current ->
                                if (FileViewerStateReducer.isCurrent(current, requestKey)) {
                                    val next = FileViewerStateReducer.applyContent(
                                        current,
                                        requestKey,
                                        FileViewerContent.LocalFilePayload(
                                            absolutePath = targetFile.absolutePath,
                                            mimeType = meta.mimeType,
                                            sizeBytes = streamResult.value.first,
                                        ),
                                    )
                                    val applied = (next.content as? FileViewerContent.LocalFilePayload)
                                        ?.absolutePath == targetFile.absolutePath
                                    keepFile = applied
                                    next
                                } else {
                                    keepFile = false
                                    current
                                }
                            }
                        }
                        else -> handleNonSuccessResult(requestKey, streamResult)
                    }
                } finally {
                    if (!keepFile) {
                        tempStore.deleteEntry(targetFile)
                    }
                }
            }
            ViewerKind.MARKDOWN, ViewerKind.CODE, ViewerKind.JSON, ViewerKind.CSV -> {
                when (val rawRes = client.fetchRawBytes(projectId, meta.path, meta.etag, maxBytes)) {
                    is FileViewerHttpResult.Success -> {
                        val text = rawRes.value.bytes.toString(Charsets.UTF_8)
                        mutableState.update {
                            FileViewerStateReducer.applyContent(
                                it,
                                requestKey,
                                FileViewerContent.TextPayload(text = text),
                            )
                        }
                    }
                    else -> handleNonSuccessResult(requestKey, rawRes)
                }
            }
            ViewerKind.BINARY, ViewerKind.UNKNOWN, ViewerKind.EXECUTABLE -> {
                mutableState.update {
                    FileViewerStateReducer.applyContent(it, requestKey, FileViewerContent.None)
                }
            }
        }
    }

    companion object {
        fun decodeStrictUtf8TextOrNull(bytes: ByteArray): String? {
            if (bytes.size.toLong() > FileViewerLimits.MAX_TEXT_PREVIEW_BYTES) return null
            if (bytes.any { it == 0.toByte() }) return null
            val decoder = Charsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
            return try {
                decoder.decode(ByteBuffer.wrap(bytes)).toString()
            } catch (_: CharacterCodingException) {
                null
            }
        }
    }
}
