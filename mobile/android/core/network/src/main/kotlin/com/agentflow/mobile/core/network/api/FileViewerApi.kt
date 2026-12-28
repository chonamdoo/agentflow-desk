package com.agentflow.mobile.core.network.api

import com.agentflow.mobile.core.model.FileMetaResponse
import com.agentflow.mobile.core.model.FileViewerJsonCodec
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.GalleryResponse
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.OutputStream
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

data class FileViewerBinaryResponse(
    val bytes: ByteArray,
    val contentType: String,
    val etag: String?,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is FileViewerBinaryResponse) return false
        return contentType == other.contentType &&
            etag == other.etag &&
            bytes.contentEquals(other.bytes)
    }

    override fun hashCode(): Int {
        var result = bytes.contentHashCode()
        result = 31 * result + contentType.hashCode()
        result = 31 * result + (etag?.hashCode() ?: 0)
        return result
    }
}

sealed interface FileViewerHttpResult<out T> {
    data class Success<T>(val value: T) : FileViewerHttpResult<T>
    data object Forbidden : FileViewerHttpResult<Nothing>
    data class Conflict(val message: String) : FileViewerHttpResult<Nothing>
    data object NotFound : FileViewerHttpResult<Nothing>
    data object TooLarge : FileViewerHttpResult<Nothing>
    data object Unsupported : FileViewerHttpResult<Nothing>
    data class Failed(val code: Int?, val message: String) : FileViewerHttpResult<Nothing>
}

@Singleton
class FileViewerClient @Inject constructor(
    okHttpClient: OkHttpClient,
) {
    private val client: OkHttpClient = okHttpClient.newBuilder()
        .followRedirects(false)
        .followSslRedirects(false)
        .build()

    suspend fun fetchMeta(projectId: String, relativePath: String): FileViewerHttpResult<FileMetaResponse> =
        withContext(Dispatchers.IO) {
            val url = buildUrl(projectId, "meta", "path" to relativePath)
                ?: return@withContext FileViewerHttpResult.Failed(null, "파일 경로가 올바르지 않아요.")
            executeRequest(Request.Builder().url(url).get().build()) { response, _ ->
                val raw = response.body?.string().orEmpty()
                FileViewerJsonCodec.decodeMeta(raw).fold(
                    onSuccess = { FileViewerHttpResult.Success(it) },
                    onFailure = { FileViewerHttpResult.Failed(response.code, "파일 정보를 해석하지 못했어요.") },
                )
            }
        }

    suspend fun headRaw(
        projectId: String,
        relativePath: String,
        expectedEtag: String? = null,
    ): FileViewerHttpResult<Pair<Long, String?>> = withContext(Dispatchers.IO) {
        val url = buildUrl(projectId, "raw", "path" to relativePath)
            ?: return@withContext FileViewerHttpResult.Failed(null, "파일 경로가 올바르지 않아요.")
        val reqBuilder = Request.Builder().url(url).head()
        if (!expectedEtag.isNullOrBlank()) {
            reqBuilder.header("If-Match", expectedEtag)
        }
        executeRequest(reqBuilder.build()) { response, _ ->
            val actualEtag = response.header("ETag")
            if (!isEtagValid(expectedEtag, actualEtag)) {
                return@executeRequest FileViewerHttpResult.Conflict("파일이 바뀌었어요. 다시 열어 주세요.")
            }
            val length = response.header("Content-Length")?.toLongOrNull() ?: 0L
            FileViewerHttpResult.Success(length to actualEtag)
        }
    }

    suspend fun fetchGallery(projectId: String, dir: String = ""): FileViewerHttpResult<GalleryResponse> =
        withContext(Dispatchers.IO) {
            val url = buildUrl(projectId, "gallery", "dir" to dir)
                ?: return@withContext FileViewerHttpResult.Failed(null, "폴더 경로가 올바르지 않아요.")
            executeRequest(Request.Builder().url(url).get().build()) { response, _ ->
                val raw = response.body?.string().orEmpty()
                FileViewerJsonCodec.decodeGallery(raw).fold(
                    onSuccess = { FileViewerHttpResult.Success(it) },
                    onFailure = { FileViewerHttpResult.Failed(response.code, "목록을 해석하지 못했어요.") },
                )
            }
        }

    suspend fun fetchPreview(
        projectId: String,
        relativePath: String,
        expectedEtag: String?,
        maxBytes: Long = FileViewerLimits.MAX_SVG_PREVIEW_BYTES,
        expectedContentType: String? = null,
    ): FileViewerHttpResult<FileViewerBinaryResponse> = withContext(Dispatchers.IO) {
        val url = buildUrl(projectId, "preview", "path" to relativePath)
            ?: return@withContext FileViewerHttpResult.Failed(null, "파일 경로가 올바르지 않아요.")
        val reqBuilder = Request.Builder().url(url).get()
        if (!expectedEtag.isNullOrBlank()) {
            reqBuilder.header("If-Match", expectedEtag)
        }
        executeRequest(reqBuilder.build()) { response, call ->
            val actualEtag = response.header("ETag")
            if (!isEtagValid(expectedEtag, actualEtag)) {
                return@executeRequest FileViewerHttpResult.Conflict("파일이 바뀌었어요. 다시 열어 주세요.")
            }
            if (maxBytes <= 0L) {
                return@executeRequest FileViewerHttpResult.TooLarge
            }
            val rawContentType = response.header("Content-Type").orEmpty()
            val baseCt = baseMediaType(rawContentType)
            val contentTypeValid = if (expectedContentType != null) {
                baseCt == baseMediaType(expectedContentType)
            } else {
                baseCt in ALLOWED_PREVIEW_CONTENT_TYPES
            }
            if (!contentTypeValid) {
                return@executeRequest FileViewerHttpResult.Unsupported
            }
            val bytes = readBytesCapped(response, maxBytes, call)
                ?: return@executeRequest FileViewerHttpResult.TooLarge
            FileViewerHttpResult.Success(FileViewerBinaryResponse(bytes, rawContentType, actualEtag))
        }
    }

    suspend fun fetchRawBytes(
        projectId: String,
        relativePath: String,
        expectedEtag: String?,
        maxBytes: Long,
    ): FileViewerHttpResult<FileViewerBinaryResponse> = withContext(Dispatchers.IO) {
        val url = buildUrl(projectId, "raw", "path" to relativePath)
            ?: return@withContext FileViewerHttpResult.Failed(null, "파일 경로가 올바르지 않아요.")
        val reqBuilder = Request.Builder().url(url).get()
        if (!expectedEtag.isNullOrBlank()) {
            reqBuilder.header("If-Match", expectedEtag)
        }
        executeRequest(reqBuilder.build()) { response, call ->
            val actualEtag = response.header("ETag")
            if (!isEtagValid(expectedEtag, actualEtag)) {
                return@executeRequest FileViewerHttpResult.Conflict("파일이 바뀌었어요. 다시 열어 주세요.")
            }
            if (maxBytes <= 0L) {
                return@executeRequest FileViewerHttpResult.TooLarge
            }
            val bytes = readBytesCapped(response, maxBytes, call)
                ?: return@executeRequest FileViewerHttpResult.TooLarge
            FileViewerHttpResult.Success(
                FileViewerBinaryResponse(
                    bytes = bytes,
                    contentType = response.header("Content-Type").orEmpty(),
                    etag = actualEtag,
                ),
            )
        }
    }

    suspend fun fetchRawToStream(
        projectId: String,
        relativePath: String,
        expectedEtag: String?,
        maxBytes: Long,
        output: OutputStream,
    ): FileViewerHttpResult<Pair<Long, String?>> = withContext(Dispatchers.IO) {
        val url = buildUrl(projectId, "raw", "path" to relativePath)
            ?: return@withContext FileViewerHttpResult.Failed(null, "파일 경로가 올바르지 않아요.")
        val reqBuilder = Request.Builder().url(url).get()
        if (!expectedEtag.isNullOrBlank()) {
            reqBuilder.header("If-Match", expectedEtag)
        }
        executeRequest(reqBuilder.build()) { response, call ->
            val actualEtag = response.header("ETag")
            if (!isEtagValid(expectedEtag, actualEtag)) {
                return@executeRequest FileViewerHttpResult.Conflict("파일이 바뀌었어요. 다시 열어 주세요.")
            }
            if (maxBytes <= 0L) {
                return@executeRequest FileViewerHttpResult.TooLarge
            }
            val contentLength = response.body?.contentLength() ?: -1L
            if (contentLength > maxBytes) {
                return@executeRequest FileViewerHttpResult.TooLarge
            }
            val stream = response.body?.byteStream()
                ?: return@executeRequest FileViewerHttpResult.Success(0L to actualEtag)
            val buffer = ByteArray(16 * 1024)
            var total = 0L
            while (!call.isCanceled()) {
                val read = stream.read(buffer)
                if (read <= 0) break
                total += read.toLong()
                if (total > maxBytes) {
                    return@executeRequest FileViewerHttpResult.TooLarge
                }
                output.write(buffer, 0, read)
            }
            if (call.isCanceled()) {
                throw IOException("canceled")
            }
            output.flush()
            FileViewerHttpResult.Success(total to actualEtag)
        }
    }

    private fun readBytesCapped(response: Response, maxBytes: Long, call: Call): ByteArray? {
        val contentLength = response.body?.contentLength() ?: -1L
        if (contentLength > maxBytes) {
            return null
        }
        val stream = response.body?.byteStream() ?: return ByteArray(0)
        val buffer = ByteArray(8192)
        val out = ByteArrayOutputStream()
        var total = 0L
        while (!call.isCanceled()) {
            val read = stream.read(buffer)
            if (read <= 0) break
            total += read.toLong()
            if (total > maxBytes) {
                return null
            }
            out.write(buffer, 0, read)
        }
        if (call.isCanceled()) {
            throw IOException("canceled")
        }
        return out.toByteArray()
    }

    private fun isStrongEtag(etag: String?): Boolean {
        val trimmed = etag?.trim() ?: return false
        return trimmed.length > 2 &&
            !trimmed.startsWith("W/", ignoreCase = true) &&
            trimmed.startsWith('"') &&
            trimmed.endsWith('"')
    }

    private fun isEtagValid(expectedEtag: String?, actualEtag: String?): Boolean {
        if (!isStrongEtag(actualEtag)) return false
        val actual = actualEtag!!.trim()
        if (expectedEtag == null) return true
        return isStrongEtag(expectedEtag) && actual == expectedEtag.trim()
    }

    private fun baseMediaType(contentType: String): String =
        contentType.substringBefore(';').trim().lowercase()

    private fun buildUrl(projectId: String, endpoint: String, query: Pair<String, String>): HttpUrl? {
        val safeProject = projectId.trim()
        if (
            safeProject.isEmpty() ||
            safeProject == "." ||
            safeProject == ".." ||
            safeProject.contains('/') ||
            safeProject.contains('\\')
        ) {
            return null
        }
        val base = DynamicHostInterceptor.PLACEHOLDER_BASE_URL.toHttpUrlOrNull() ?: return null
        return base.newBuilder()
            .addPathSegment("api")
            .addPathSegment("projects")
            .addPathSegment(safeProject)
            .addPathSegment("files")
            .addPathSegment(endpoint)
            .addQueryParameter(query.first, query.second)
            .build()
    }

    private suspend fun <T> executeRequest(
        request: Request,
        onSuccess: (Response, Call) -> FileViewerHttpResult<T>,
    ): FileViewerHttpResult<T> {
        if (request.url.queryParameterNames.any { it.lowercase() in FORBIDDEN_QUERY_CREDENTIAL_KEYS }) {
            return FileViewerHttpResult.Forbidden
        }
        val call = client.newCall(request)
        return suspendCancellableCoroutine { continuation ->
            continuation.invokeOnCancellation {
                call.cancel()
            }
            try {
                call.execute().use { response ->
                    val result = when (response.code) {
                        in 200..299 -> onSuccess(response, call)
                        in 300..399 -> FileViewerHttpResult.Forbidden
                        401, 403 -> FileViewerHttpResult.Forbidden
                        404 -> FileViewerHttpResult.NotFound
                        409, 412 -> FileViewerHttpResult.Conflict("파일이 바뀌었어요. 다시 열어 주세요.")
                        413 -> FileViewerHttpResult.TooLarge
                        415 -> FileViewerHttpResult.Unsupported
                        else -> FileViewerHttpResult.Failed(response.code, "요청을 완료하지 못했어요 (${response.code}).")
                    }
                    if (continuation.isActive) {
                        continuation.resume(result)
                    }
                }
            } catch (_: IOException) {
                if (continuation.isActive) {
                    continuation.resume(FileViewerHttpResult.Failed(null, "네트워크 연결을 확인해 주세요."))
                }
            } catch (t: Throwable) {
                if (continuation.isActive) {
                    continuation.resumeWithException(t)
                } else {
                    throw t
                }
            }
        }
    }

    companion object {
        private val ALLOWED_PREVIEW_CONTENT_TYPES = setOf(
            "text/html",
            "image/svg+xml",
        )
        private val FORBIDDEN_QUERY_CREDENTIAL_KEYS = setOf(
            "token",
            "access_token",
            "bearer",
            "auth",
            "authorization",
            "secret",
            "password",
            "key",
            "api_key",
            "signature",
            "sig",
        )
    }
}
