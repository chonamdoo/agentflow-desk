package com.agentflow.mobile

import android.content.Intent
import android.net.Uri
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.CODE_SEARCH_ASYNC_CHAR_THRESHOLD
import com.agentflow.mobile.core.designsystem.components.nara.CODE_SEARCH_ASYNC_LINE_THRESHOLD
import com.agentflow.mobile.core.designsystem.components.nara.MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP
import com.agentflow.mobile.core.designsystem.components.nara.MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_PX
import com.agentflow.mobile.core.designsystem.components.nara.clampScrollContentWidthDp
import com.agentflow.mobile.core.designsystem.components.nara.computeTableColumnLayout
import com.agentflow.mobile.core.designsystem.components.nara.computeTableColumnWidths
import com.agentflow.mobile.core.designsystem.components.nara.computeTotalTableWidth
import com.agentflow.mobile.core.designsystem.components.nara.findMatchingCodeLines
import com.agentflow.mobile.core.designsystem.components.nara.maxTableColumnWidthDp
import com.agentflow.mobile.core.designsystem.components.nara.partitionTableColumnsIntoPages
import com.agentflow.mobile.core.designsystem.components.nara.resolveTableColumnCount
import com.agentflow.mobile.core.designsystem.components.nara.searchCodeLines
import com.agentflow.mobile.core.designsystem.components.nara.selectWidestLineCandidates
import com.agentflow.mobile.core.designsystem.components.nara.shouldSearchCodeLinesAsync
import com.agentflow.mobile.core.model.BoundedJsonNode
import com.agentflow.mobile.core.model.BoundedJsonParseResult
import com.agentflow.mobile.core.model.BoundedJsonParser
import com.agentflow.mobile.core.model.CsvParseResult
import com.agentflow.mobile.core.model.CsvRfc4180Parser
import com.agentflow.mobile.core.model.ExecutableApprovalKey
import com.agentflow.mobile.core.model.FileMetaResponse
import com.agentflow.mobile.core.model.FileViewerContent
import com.agentflow.mobile.core.model.FileViewerJsonCodec
import com.agentflow.mobile.core.model.FileViewerLimits
import com.agentflow.mobile.core.model.FileViewerPhase
import com.agentflow.mobile.core.model.FileViewerState
import com.agentflow.mobile.core.model.FileViewerStateReducer
import com.agentflow.mobile.core.model.GalleryItem
import com.agentflow.mobile.core.model.GalleryNavigation
import com.agentflow.mobile.core.model.GalleryResponse
import com.agentflow.mobile.core.model.ViewerKind
import com.agentflow.mobile.core.model.middleTruncateFilename
import com.agentflow.mobile.core.network.api.FileViewerClient
import com.agentflow.mobile.core.network.api.FileViewerHttpResult
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.fileviewer.FileViewerController
import com.agentflow.mobile.fileviewer.FileViewerShareHelper
import com.agentflow.mobile.fileviewer.FileViewerTempStore
import java.io.File
import java.nio.file.Files
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.job
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FileViewerTests {

    @Test
    fun parsesAllViewerKindsAndUnknownFallbackFromCamelCaseJson() {
        val kinds = listOf(
            "image" to ViewerKind.IMAGE,
            "svg" to ViewerKind.SVG,
            "markdown" to ViewerKind.MARKDOWN,
            "html" to ViewerKind.HTML,
            "code" to ViewerKind.CODE,
            "json" to ViewerKind.JSON,
            "csv" to ViewerKind.CSV,
            "pdf" to ViewerKind.PDF,
            "audio" to ViewerKind.AUDIO,
            "video" to ViewerKind.VIDEO,
            "binary" to ViewerKind.BINARY,
            "executable" to ViewerKind.EXECUTABLE,
            "future_format" to ViewerKind.UNKNOWN,
        )
        for ((wire, expected) in kinds) {
            val payload = """
                {
                  "exists": true,
                  "path": "docs/sample.dat",
                  "name": "sample.dat",
                  "sizeBytes": 1234,
                  "etag": "\"abc123\"",
                  "viewerKind": "$wire",
                  "mimeType": "application/octet-stream",
                  "isExecutable": false,
                  "previewable": true,
                  "maxPreviewBytes": 1048576
                }
            """.trimIndent()
            val meta = FileViewerJsonCodec.decodeMeta(payload).getOrThrow()
            assertEquals(expected, meta.viewerKind)
            assertEquals(1234L, meta.sizeBytes)
            assertEquals("\"abc123\"", meta.etag)
        }

        val galleryPayload = """
            {
              "dir": "assets",
              "truncated": true,
              "items": [
                {
                  "index": 0,
                  "path": "assets/one.png",
                  "name": "one.png",
                  "sizeBytes": 512,
                  "etag": "\"e1\"",
                  "viewerKind": "image",
                  "mimeType": "image/png",
                  "isExecutable": false,
                  "previewable": true,
                  "maxPreviewBytes": 20971520
                },
                {
                  "index": 1,
                  "path": "assets/two.svg",
                  "name": "two.svg",
                  "sizeBytes": 256,
                  "etag": "\"e2\"",
                  "viewerKind": "svg",
                  "mimeType": "image/svg+xml",
                  "isExecutable": false,
                  "previewable": true,
                  "maxPreviewBytes": 2097152
                }
              ]
            }
        """.trimIndent()
        val gallery = FileViewerJsonCodec.decodeGallery(galleryPayload).getOrThrow()
        assertEquals("assets", gallery.dir)
        assertTrue(gallery.truncated)
        assertEquals(2, gallery.items.size)
        assertEquals(ViewerKind.SVG, gallery.items[1].viewerKind)
    }

    @Test
    fun csvRfc4180HandlesBomCrlfQuotedMultilineFormulaAndLimits() {
        val raw = "\uFEFFname,note,formula\r\n\"Kim\",\"line1\r\nline\"\"2\"\"\",\"=SUM(A1:A2)\"\r\nLee,plain,@cmd"
        val result = CsvRfc4180Parser.parse(raw)
        assertTrue(result is CsvParseResult.Parsed)
        val table = (result as CsvParseResult.Parsed).table
        assertEquals(listOf("name", "note", "formula"), table.headers)
        assertEquals(2, table.rows.size)
        assertEquals("line1\r\nline\"2\"", table.rows[0][1])
        assertEquals("=SUM(A1:A2)", table.rows[0][2])
        assertEquals("@cmd", table.rows[1][2])

        val tooManyRows = (0..5).joinToString("\n") { "a,b" }
        assertTrue(CsvRfc4180Parser.parse(tooManyRows, maxRows = 3) is CsvParseResult.LimitExceeded)
        assertTrue(CsvRfc4180Parser.parse("a,b,c,d", maxCols = 3) is CsvParseResult.LimitExceeded)
        assertTrue(CsvRfc4180Parser.parse("a,b\nc,d\ne,f", maxCells = 4) is CsvParseResult.LimitExceeded)
    }

    @Test
    fun boundedJsonPreservesRawIntegersDuplicateKeysTablesAndLimits() {
        val raw = """{"id":9007199254740993,"dup":"first","dup":"second"}"""
        val parsed = BoundedJsonParser.parse(raw) as BoundedJsonParseResult.Parsed
        val obj = parsed.root as BoundedJsonNode.ObjectNode
        assertEquals(3, obj.entries.size)
        assertEquals("9007199254740993", (obj.entries[0].second as BoundedJsonNode.NumberNode).rawText)
        assertEquals("first", (obj.entries[1].second as BoundedJsonNode.StringNode).value)
        assertEquals("second", (obj.entries[2].second as BoundedJsonNode.StringNode).value)

        val tableJson = """[{"name":"a","count":1},{"name":"b","extra":true}]"""
        val tableParsed = BoundedJsonParser.parse(tableJson) as BoundedJsonParseResult.Parsed
        assertNotNull(tableParsed.tableProjection)
        assertEquals(listOf("name", "count", "extra"), tableParsed.tableProjection!!.columns)
        assertEquals(2, tableParsed.tableProjection!!.rows.size)

        val deep = "[".repeat(10) + "1" + "]".repeat(10)
        assertTrue(BoundedJsonParser.parse(deep, maxDepth = 5) is BoundedJsonParseResult.LimitExceeded)
        assertTrue(BoundedJsonParser.parse("[1,2,3,4,5]", maxNodes = 4) is BoundedJsonParseResult.LimitExceeded)
        assertTrue(BoundedJsonParser.parse("{bad") is BoundedJsonParseResult.Invalid)
    }

    @Test
    fun middleTruncateFilenamePreservesExtension() {
        assertEquals("short.jpg", middleTruncateFilename("short.jpg", maxChars = 24))
        val truncated = middleTruncateFilename("very_long_report_filename_2026_final_version.pdf", maxChars = 24)
        assertTrue(truncated.length <= 24)
        assertTrue(truncated.endsWith(".pdf"))
        assertTrue(truncated.contains("…"))

        val korean = middleTruncateFilename("아주긴한글보고서파일이름최종본버전입니다.png", maxChars = 16)
        assertTrue(korean.length <= 16)
        assertTrue(korean.endsWith(".png"))
        assertTrue(korean.contains("…"))
    }

    @Test
    fun f5GalleryNavigationBoundsZoomAndPanLock() {
        assertFalse(GalleryNavigation.canNavigate(0))
        assertFalse(GalleryNavigation.canNavigate(1))
        assertTrue(GalleryNavigation.canNavigate(2))

        assertEquals(0, GalleryNavigation.prevIndex(0, 3))
        assertEquals(2, GalleryNavigation.nextIndex(2, 3))
        assertEquals(1, GalleryNavigation.nextIndex(0, 3))
        assertEquals(1, GalleryNavigation.prevIndex(2, 3))
        assertEquals("(1/1)", GalleryNavigation.formatCounter(0, 1))
        assertEquals("(2/2)", GalleryNavigation.formatCounter(5, 2))

        assertEquals(FileViewerLimits.MIN_ZOOM, GalleryNavigation.clampZoom(0.2f), 0.001f)
        assertEquals(FileViewerLimits.MAX_ZOOM, GalleryNavigation.clampZoom(20f), 0.001f)
        assertEquals(FileViewerLimits.MIN_ZOOM, GalleryNavigation.clampZoom(Float.NaN), 0.001f)
        assertTrue(GalleryNavigation.isPagerScrollEnabled(1f))
        assertFalse(GalleryNavigation.isPagerScrollEnabled(1.5f))
        assertFalse(GalleryNavigation.isPagerScrollEnabled(8f))

        assertTrue(GalleryNavigation.shouldSwipePage(dx = 250f, dy = 20f, widthPx = 1000f, zoom = 1f))
        assertFalse(GalleryNavigation.shouldSwipePage(dx = 150f, dy = 10f, widthPx = 1000f, zoom = 1f))
        assertFalse(GalleryNavigation.shouldSwipePage(dx = 250f, dy = 200f, widthPx = 1000f, zoom = 1f))
        assertFalse(GalleryNavigation.shouldSwipePage(dx = 300f, dy = 0f, widthPx = 1000f, zoom = 2f))
    }

    @Test
    fun f6GenerationStalenessForbiddenConflictAndExecutableGate() {
        val initial = FileViewerState(viewerId = "v-1")
        val (loadingA, keyA) = FileViewerStateReducer.beginSelection(initial, "a.txt")
        val (loadingB, keyB) = FileViewerStateReducer.beginSelection(loadingA, "b.txt")

        val metaA = FileMetaResponse(
            exists = true,
            path = "a.txt",
            name = "a.txt",
            sizeBytes = 10,
            etag = "\"ea\"",
            viewerKind = ViewerKind.CODE,
            mimeType = "text/plain",
            isExecutable = false,
            previewable = true,
            maxPreviewBytes = 1024,
        )
        val afterStaleA = FileViewerStateReducer.applyMeta(loadingB, keyA, metaA)
        assertEquals("b.txt", afterStaleA.activePath)
        assertNull(afterStaleA.meta)

        val metaB = metaA.copy(path = "b.txt", name = "b.txt", etag = "\"eb\"")
        val afterMetaB = FileViewerStateReducer.applyMeta(afterStaleA, keyB, metaB)
        val afterContentB = FileViewerStateReducer.applyContent(
            afterMetaB,
            keyB.copy(etag = "\"eb\""),
            FileViewerContent.TextPayload("hello B"),
        )
        assertEquals(FileViewerPhase.Ready, afterContentB.phase)

        val afterForbidden = FileViewerStateReducer.applyForbidden(afterContentB, keyB.copy(etag = "\"eb\""))
        assertTrue(afterForbidden.phase is FileViewerPhase.Forbidden)
        assertNull(afterForbidden.meta)
        assertNull(afterForbidden.activeEtag)
        assertEquals(FileViewerContent.None, afterForbidden.content)

        val afterConflict = FileViewerStateReducer.applyConflictOrMismatch(afterContentB, keyB.copy(etag = "\"eb\""))
        assertTrue(afterConflict.phase is FileViewerPhase.ReloadRequired)
        assertEquals(FileViewerContent.None, afterConflict.content)

        val (execLoading, execKey1) = FileViewerStateReducer.beginSelection(initial, "run.sh")
        val execMetaV1 = metaA.copy(
            path = "run.sh",
            name = "run.sh",
            viewerKind = ViewerKind.EXECUTABLE,
            isExecutable = true,
            etag = "\"v1\"",
        )
        val gatedV1 = FileViewerStateReducer.applyMeta(execLoading, execKey1, execMetaV1)
        assertTrue(gatedV1.phase is FileViewerPhase.ExecutableWarning)
        assertEquals(FileViewerContent.None, gatedV1.content)

        val blockedContent = FileViewerStateReducer.applyContent(
            gatedV1,
            execKey1.copy(etag = "\"v1\""),
            FileViewerContent.TextPayload("echo hi"),
        )
        assertTrue(blockedContent.phase is FileViewerPhase.ExecutableWarning)

        val approvedV1 = FileViewerStateReducer.approveExecutable(gatedV1, ExecutableApprovalKey("run.sh", "\"v1\""))
        val readyV1 = FileViewerStateReducer.applyContent(
            approvedV1,
            execKey1.copy(etag = "\"v1\""),
            FileViewerContent.TextPayload("echo hi"),
        )
        assertEquals(FileViewerPhase.Ready, readyV1.phase)

        val (execReloadV2, execKey2) = FileViewerStateReducer.beginSelection(readyV1, "run.sh")
        val gatedV2 = FileViewerStateReducer.applyMeta(execReloadV2, execKey2, execMetaV1.copy(etag = "\"v2\""))
        assertTrue(gatedV2.phase is FileViewerPhase.ExecutableWarning)
    }

    @Test
    fun tempStoreIsolatesInternalAndShareDirsAndSweepsStale() {
        val root = Files.createTempDirectory("af-fv-store").toFile()
        try {
            var nowMs = 1_000_000L
            val store = FileViewerTempStore(cacheDir = root, clockMs = { nowMs })

            val internalFile = store.writeInternalBytes("../escape/secret.pdf", byteArrayOf(1, 2, 3))
            val shareFile = store.createShareCopy("dir\\report\u202E.png", byteArrayOf(4, 5, 6))

            assertTrue(store.isInsideInternalDir(internalFile))
            assertFalse(store.isInsideShareDir(internalFile))
            assertTrue(store.isInsideShareDir(shareFile))
            assertFalse(store.isInsideInternalDir(shareFile))
            assertEquals("secret.pdf", internalFile.name)
            assertFalse(shareFile.name.contains('\u202E'))

            internalFile.parentFile?.setLastModified(nowMs - FileViewerLimits.STALE_TEMP_TTL_MS - 1_000L)
            shareFile.parentFile?.setLastModified(nowMs - 5_000L)
            val swept = store.sweepStale()
            assertEquals(1, swept)
            assertFalse(internalFile.exists())
            assertTrue(shareFile.exists())

            val freshInternal = store.writeInternalBytes("a.mp4", byteArrayOf(7))
            store.clearInternalDir()
            assertFalse(freshInternal.exists())
            assertTrue(shareFile.exists())

            assertEquals(1, store.sweepStale(onStartup = true))
            assertFalse(shareFile.exists())
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun clientUsesHeadersOnlyVerifiesEtagAndBlocksRedirects() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(
                baseUrl = server.url("/").toString().trimEnd('/'),
                bearerToken = "secret-bearer-token",
                hostId = "local-1",
            )
            val okHttp = OkHttpClient.Builder()
                .addInterceptor(DynamicHostInterceptor(registry))
                .build()
            val client = FileViewerClient(okHttp)

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(
                        """{"exists":true,"path":"a.md","name":"a.md","sizeBytes":5,"etag":"\"e1\"","viewerKind":"markdown","mimeType":"text/markdown","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                    ),
            )
            val metaRes = client.fetchMeta("proj-1", "a.md")
            assertTrue(metaRes is FileViewerHttpResult.Success)
            val metaReq = server.takeRequest()
            assertTrue(metaReq.path!!.startsWith("/api/projects/proj-1/files/meta?path=a.md"))
            assertFalse(metaReq.path!!.contains("secret-bearer-token"))
            assertFalse(metaReq.path!!.contains("token="))

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e2\"")
                    .setBody("changed"),
            )
            val mismatchRes = client.fetchRawBytes("proj-1", "a.md", "\"e1\"", 1024L)
            assertTrue(mismatchRes is FileViewerHttpResult.Conflict)
            val rawReq = server.takeRequest()
            assertEquals("\"e1\"", rawReq.getHeader("If-Match"))

            server.enqueue(MockResponse().setResponseCode(403))
            assertTrue(client.fetchRawBytes("proj-1", "a.md", "\"e1\"", 1024L) is FileViewerHttpResult.Forbidden)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(302)
                    .setHeader("Location", "https://example.invalid/evil"),
            )
            assertTrue(client.fetchRawBytes("proj-1", "a.md", "\"e1\"", 1024L) is FileViewerHttpResult.Forbidden)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e1\"")
                    .setHeader("Content-Length", "42"),
            )
            val headRes = client.headRaw("proj-1", "a.md", "\"e1\"")
            assertTrue(headRes is FileViewerHttpResult.Success)
            assertEquals(42L to "\"e1\"", (headRes as FileViewerHttpResult.Success).value)
            assertEquals("HEAD", server.takeRequest().method)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun shareHelperEnforcesReadOnlyFlagsAndBlocksExecutableOrHtmlAutoOpen() {
        assertFalse(FileViewerShareHelper.isDirectOpenAllowed(ViewerKind.HTML, isExecutable = false))
        assertFalse(FileViewerShareHelper.isDirectOpenAllowed(ViewerKind.SVG, isExecutable = false))
        assertFalse(FileViewerShareHelper.isDirectOpenAllowed(ViewerKind.CODE, isExecutable = true))
        assertTrue(FileViewerShareHelper.isDirectOpenAllowed(ViewerKind.PDF, isExecutable = false))

        val uri = Uri.parse("content://com.agentflow.mobile.fileprovider/preview/b1/page.html")
        assertNull(
            FileViewerShareHelper.buildReadOnlySendIntent(
                uri = uri,
                mimeType = "text/plain",
                displayName = "run.sh",
                viewerKind = ViewerKind.EXECUTABLE,
                isExecutable = true,
            ),
        )

        val chooser = FileViewerShareHelper.buildReadOnlySendIntent(
            uri = uri,
            mimeType = "text/html",
            displayName = "page.html",
            viewerKind = ViewerKind.HTML,
            isExecutable = false,
        )!!
        assertEquals(Intent.ACTION_CHOOSER, chooser.action)
        assertTrue((chooser.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0)
        assertEquals(0, chooser.flags and Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        assertEquals(0, chooser.flags and Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        assertEquals(0, chooser.flags and Intent.FLAG_GRANT_PREFIX_URI_PERMISSION)
        val inner = chooser.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)!!
        assertEquals("application/octet-stream", inner.type)
        assertEquals(0, inner.flags and Intent.FLAG_GRANT_WRITE_URI_PERMISSION)

        assertNull(
            FileViewerShareHelper.buildReadOnlySendIntent(
                uri = uri,
                mimeType = "text/plain",
                displayName = "tool",
                viewerKind = ViewerKind.EXECUTABLE,
                isExecutable = false,
            ),
        )
    }

    @Test
    fun tsvDelimiterStrictZoomAndNullEtagStaleness() {
        assertEquals('\t', CsvRfc4180Parser.delimiterForMimeType("text/tab-separated-values; charset=utf-8"))
        assertEquals(',', CsvRfc4180Parser.delimiterForMimeType("text/csv; charset=utf-8"))
        val tsv = "colA\tcolB\n1\t\"a,b\""
        val parsed = CsvRfc4180Parser.parse(
            tsv,
            delimiter = CsvRfc4180Parser.delimiterForMimeType("text/tab-separated-values; charset=utf-8"),
        ) as CsvParseResult.Parsed
        assertEquals(listOf("colA", "colB"), parsed.table.headers)
        assertEquals(listOf("1", "a,b"), parsed.table.rows[0])

        assertTrue(GalleryNavigation.isPagerScrollEnabled(1f))
        assertFalse(GalleryNavigation.isPagerScrollEnabled(1.0005f))

        val noEtagState = FileViewerState(
            viewerId = "v-etag",
            activeGeneration = 2L,
            activePath = "a.txt",
            activeEtag = null,
        )
        assertFalse(
            FileViewerStateReducer.isCurrent(
                noEtagState,
                com.agentflow.mobile.core.model.FileViewerRequestKey("v-etag", 2L, "a.txt", "\"e1\""),
            ),
        )

        val largeArrayRows = (0 until 501).joinToString(",") {
            val cols = (0 until 200).joinToString(",") { c -> "\"c$c\":1" }
            "{$cols}"
        }
        val oversizedJson = BoundedJsonParser.parse("[$largeArrayRows]", maxNodes = 200_000) as BoundedJsonParseResult.Parsed
        assertNull(oversizedJson.tableProjection)
    }

    @Test
    fun missingEtagFailsClosedAndFetchPreviewEnforcesByteCapMimeAndPathSafety() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(
                baseUrl = server.url("/").toString().trimEnd('/'),
                bearerToken = "tok",
                hostId = "local-1",
            )
            val okHttp = OkHttpClient.Builder()
                .addInterceptor(DynamicHostInterceptor(registry))
                .build()
            val client = FileViewerClient(okHttp)

            assertTrue(client.fetchMeta(".", "a.md") is FileViewerHttpResult.Failed)
            assertTrue(client.fetchMeta("..", "a.md") is FileViewerHttpResult.Failed)

            server.enqueue(MockResponse().setResponseCode(200).setBody("no-etag"))
            assertTrue(client.fetchRawBytes("proj-1", "a.md", "\"e1\"", 1024L) is FileViewerHttpResult.Conflict)
            server.takeRequest()

            server.enqueue(MockResponse().setResponseCode(200).setHeader("Content-Length", "5"))
            assertTrue(client.headRaw("proj-1", "a.md", "\"e1\"") is FileViewerHttpResult.Conflict)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "image/svg+xml; charset=utf-8")
                    .setBody("<svg/>"),
            )
            assertTrue(
                client.fetchPreview("proj-1", "a.svg", "\"e1\"", maxBytes = 1024L, expectedContentType = "image/svg+xml")
                    is FileViewerHttpResult.Conflict,
            )
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e1\"")
                    .setHeader("Content-Type", "text/plain")
                    .setBody("<svg/>"),
            )
            assertTrue(
                client.fetchPreview("proj-1", "a.svg", "\"e1\"", maxBytes = 1024L, expectedContentType = "image/svg+xml")
                    is FileViewerHttpResult.Unsupported,
            )
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e1\"")
                    .setHeader("Content-Type", "text/html; charset=utf-8")
                    .setBody("x".repeat(64)),
            )
            assertTrue(
                client.fetchPreview("proj-1", "a.html", "\"e1\"", maxBytes = 16L, expectedContentType = "text/html")
                    is FileViewerHttpResult.TooLarge,
            )
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e1\"")
                    .setHeader("Content-Type", "text/html; charset=utf-8")
                    .setBody("<p>ok</p>"),
            )
            val okPreview = client.fetchPreview(
                "proj-1",
                "a.html",
                "\"e1\"",
                maxBytes = 1024L,
                expectedContentType = "text/html",
            )
            assertTrue(okPreview is FileViewerHttpResult.Success)
            server.takeRequest()
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun controllerLoadGallery403ResetsStateAndCancelsActiveLoad() = runBlocking {
        val root = Files.createTempDirectory("af-fv-ctrl-403").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.contains("/gallery") -> MockResponse().setResponseCode(403)
                    path.contains("/meta") -> MockResponse()
                        .setResponseCode(200)
                        .setHeader("Content-Type", "application/json")
                        .setBody(
                            """{"exists":true,"path":"slow.pdf","name":"slow.pdf","sizeBytes":10,"etag":"\"e1\"","viewerKind":"pdf","mimeType":"application/pdf","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                        )
                    path.contains("/raw") -> MockResponse()
                        .setResponseCode(200)
                        .setHeader("ETag", "\"e1\"")
                        .setBody("slow-data")
                        .setBodyDelay(1, TimeUnit.SECONDS)
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val siblingFile = store.writeInternalBytes("keep.pdf", byteArrayOf(9), viewerId = "viewer-B")
            val ownedFile = store.writeInternalBytes("wipe.pdf", byteArrayOf(1), viewerId = "viewer-A")
            var revoked = false
            val controller = FileViewerController(
                projectId = "proj-1",
                client = client,
                tempStore = store,
                scope = scope,
                viewerId = "viewer-A",
                onRevokeShare = { _, _ -> revoked = true },
            )
            val shareFile = store.createShareCopy("shared.pdf", byteArrayOf(2))
            controller.registerShareCopy(null, shareFile)

            controller.openFile("slow.pdf")
            withTimeout(5_000L) {
                controller.state.first { it.activePath == "slow.pdf" && it.activeEtag == "\"e1\"" }
            }
            val generationBefore403 = controller.state.value.activeGeneration

            controller.loadGallery("")
            val finalState = withTimeout(5_000L) {
                controller.state.first { it.phase is FileViewerPhase.Forbidden }
            }
            assertTrue(finalState.activeGeneration > generationBefore403)
            assertNull(finalState.meta)
            assertNull(finalState.gallery)
            assertNull(finalState.activeEtag)
            assertEquals(FileViewerContent.None, finalState.content)
            assertTrue(finalState.approvedExecutables.isEmpty())
            assertFalse(ownedFile.exists())
            assertTrue(siblingFile.exists())
            assertTrue(revoked)
            assertFalse(shareFile.exists())
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun controllerRejectsBinaryAndOversizedExecutablesAndMapsErrorsProperly() = runBlocking {
        assertNull(FileViewerController.decodeStrictUtf8TextOrNull(byteArrayOf(0xFF.toByte(), 0xFE.toByte())))
        val root = Files.createTempDirectory("af-fv-ctrl-exec").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val controller = FileViewerController("proj-1", client, store, scope, viewerId = "v-exec")

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(
                        """{"exists":true,"path":"bin.sh","name":"bin.sh","sizeBytes":4,"etag":"\"e1\"","viewerKind":"executable","mimeType":"application/octet-stream","isExecutable":true,"previewable":true,"maxPreviewBytes":1048576}""",
                    ),
            )
            controller.openFile("bin.sh")
            withTimeout(5_000L) { controller.state.first { it.phase is FileViewerPhase.ExecutableWarning } }

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e1\"")
                    .setBody(okio.Buffer().write(byteArrayOf(0x7F, 'E'.code.toByte(), 0x00, 'F'.code.toByte()))),
            )
            controller.confirmExecutableRead(ExecutableApprovalKey("bin.sh", "\"e1\""))
            val binaryState = withTimeout(5_000L) { controller.state.first { it.phase == FileViewerPhase.Ready } }
            assertEquals(FileViewerContent.None, binaryState.content)

            val hugeSize = FileViewerLimits.MAX_TEXT_PREVIEW_BYTES + 1L
            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(
                        """{"exists":true,"path":"huge.sh","name":"huge.sh","sizeBytes":$hugeSize,"etag":"\"e2\"","viewerKind":"executable","mimeType":"text/plain","isExecutable":true,"previewable":true,"maxPreviewBytes":2097152}""",
                    ),
            )
            controller.openFile("huge.sh")
            withTimeout(5_000L) {
                controller.state.first { it.activePath == "huge.sh" && it.phase is FileViewerPhase.ExecutableWarning }
            }
            val requestCountBeforeConfirm = server.requestCount
            controller.confirmExecutableRead(ExecutableApprovalKey("huge.sh", "\"e2\""))
            val hugeState = withTimeout(5_000L) {
                controller.state.first { it.activePath == "huge.sh" && it.phase == FileViewerPhase.Ready }
            }
            assertEquals(FileViewerContent.None, hugeState.content)
            assertEquals(requestCountBeforeConfirm, server.requestCount)

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(
                        """{"exists":true,"path":"bad.html","name":"bad.html","sizeBytes":10,"etag":"\"eh\"","viewerKind":"html","mimeType":"text/html","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                    ),
            )
            server.enqueue(MockResponse().setResponseCode(500))
            controller.openFile("bad.html")
            val htmlErrorState = withTimeout(5_000L) {
                controller.state.first { it.activePath == "bad.html" && it.phase is FileViewerPhase.Failed }
            }
            assertTrue(htmlErrorState.phase is FileViewerPhase.Failed)
            assertEquals(requestCountBeforeConfirm + 2, server.requestCount)

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(
                        """{"exists":true,"path":"gone.txt","name":"gone.txt","sizeBytes":10,"etag":"\"eg\"","viewerKind":"code","mimeType":"text/plain","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                    ),
            )
            server.enqueue(MockResponse().setResponseCode(404))
            controller.openFile("gone.txt")
            val notFoundState = withTimeout(5_000L) {
                controller.state.first { it.activePath == "gone.txt" && it.phase is FileViewerPhase.Failed }
            }
            assertTrue(notFoundState.phase is FileViewerPhase.Failed)

            delay(10L)
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun perViewerTempDirIsolationAndWipeOnClose() {
        val root = Files.createTempDirectory("af-fv-isolation").toFile()
        try {
            val store = FileViewerTempStore(root)
            val fileA = store.writeInternalBytes("a.pdf", byteArrayOf(1), viewerId = "viewer-A")
            val fileB = store.writeInternalBytes("b.pdf", byteArrayOf(2), viewerId = "viewer-B")
            assertTrue(store.isInsideInternalDir(fileA))
            assertTrue(store.isInsideInternalDir(fileB))

            store.clearViewerInternalDir("viewer-A")
            assertFalse(fileA.exists())
            assertTrue(fileB.exists())

            val gallery = GalleryResponse(
                dir = "docs",
                items = listOf(
                    GalleryItem(
                        index = 0,
                        path = "docs/one.png",
                        name = "one.png",
                        sizeBytes = 10,
                        etag = "\"e1\"",
                        viewerKind = ViewerKind.IMAGE,
                        mimeType = "image/png",
                        isExecutable = false,
                        previewable = true,
                        maxPreviewBytes = 1024,
                    ),
                ),
            )
            val dirtyState = FileViewerState(
                viewerId = "viewer-A",
                activeGeneration = 3L,
                activePath = "docs/one.png",
                activeEtag = "\"e1\"",
                gallery = gallery,
                approvedExecutables = setOf(ExecutableApprovalKey("run.sh", "\"es\"")),
            )
            val wiped = FileViewerStateReducer.wipeOnClose(dirtyState)
            assertNull(wiped.gallery)
            assertTrue(wiped.approvedExecutables.isEmpty())
            assertNull(wiped.activePath)
            assertNull(wiped.activeEtag)
            assertEquals(FileViewerContent.None, wiped.content)
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun executableViewerKindWithFlagFalseRequiresApprovalBeforeRawFetch() = runBlocking {
        val initial = FileViewerState(viewerId = "v-exec-kind")
        val (loading, key) = FileViewerStateReducer.beginSelection(initial, "tool.bin")
        val meta = FileMetaResponse(
            exists = true,
            path = "tool.bin",
            name = "tool.bin",
            sizeBytes = 12,
            etag = "\"ek1\"",
            viewerKind = ViewerKind.EXECUTABLE,
            mimeType = "application/octet-stream",
            isExecutable = false,
            previewable = true,
            maxPreviewBytes = 1024,
        )
        assertTrue(meta.isExecutableFile)
        val gated = FileViewerStateReducer.applyMeta(loading, key, meta)
        assertTrue(gated.phase is FileViewerPhase.ExecutableWarning)
        assertEquals(FileViewerContent.None, gated.content)
        val blocked = FileViewerStateReducer.applyContent(
            gated,
            key.copy(etag = "\"ek1\""),
            FileViewerContent.TextPayload("echo blocked"),
        )
        assertTrue(blocked.phase is FileViewerPhase.ExecutableWarning)
        assertEquals(FileViewerContent.None, blocked.content)

        val root = Files.createTempDirectory("af-fv-exec-kind").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val controller = FileViewerController("proj-1", client, store, scope, viewerId = "v-exec-kind")

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(
                        """{"exists":true,"path":"tool.bin","name":"tool.bin","sizeBytes":12,"etag":"\"ek1\"","viewerKind":"executable","mimeType":"application/octet-stream","isExecutable":false,"previewable":true,"maxPreviewBytes":1024}""",
                    ),
            )
            controller.openFile("tool.bin")
            val warningState = withTimeout(5_000L) {
                controller.state.first { it.phase is FileViewerPhase.ExecutableWarning }
            }
            assertEquals(ExecutableApprovalKey("tool.bin", "\"ek1\""), (warningState.phase as FileViewerPhase.ExecutableWarning).key)
            assertEquals(1, server.requestCount)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"ek1\"")
                    .setBody("echo allowed"),
            )
            controller.confirmExecutableRead(ExecutableApprovalKey("tool.bin", "\"ek1\""))
            val readyState = withTimeout(5_000L) {
                controller.state.first { it.phase == FileViewerPhase.Ready }
            }
            assertEquals(FileViewerContent.TextPayload("echo allowed"), readyState.content)
            assertEquals(2, server.requestCount)
            assertTrue(server.takeRequest().path!!.contains("/raw"))
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun controllerRevokesAndDeletesAllSequentialShareCopiesOn403AndDispose() = runBlocking {
        val root = Files.createTempDirectory("af-fv-share-revoke").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val revokedFiles = mutableListOf<File>()
            val controller = FileViewerController(
                projectId = "proj-1",
                client = client,
                tempStore = store,
                scope = scope,
                viewerId = "v-share",
                onRevokeShare = { _, file ->
                    if (file != null) revokedFiles.add(file)
                },
            )

            val share1 = store.createShareCopy("first.pdf", byteArrayOf(1))
            val share2 = store.createShareCopy("second.pdf", byteArrayOf(2))
            controller.registerShareCopy(null, share1)
            controller.registerShareCopy(null, share2)

            server.enqueue(MockResponse().setResponseCode(403))
            controller.openFile("forbidden.pdf")
            withTimeout(5_000L) {
                controller.state.first { it.phase is FileViewerPhase.Forbidden }
            }
            assertTrue(revokedFiles.contains(share1))
            assertTrue(revokedFiles.contains(share2))
            assertFalse(share1.exists())
            assertFalse(share2.exists())

            val share3 = store.createShareCopy("third.pdf", byteArrayOf(3))
            controller.registerShareCopy(null, share3)
            controller.dispose()
            assertTrue(revokedFiles.contains(share3))
            assertFalse(share3.exists())
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun controllerHtmlPreviewSuccessWithRaw404Or500TransitionsToFailure() = runBlocking {
        val root = Files.createTempDirectory("af-fv-html-raw").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val controller = FileViewerController("proj-1", client, store, scope, viewerId = "v-html")

            for (rawCode in listOf(404, 500)) {
                val path = "page-$rawCode.html"
                server.enqueue(
                    MockResponse()
                        .setResponseCode(200)
                        .setHeader("Content-Type", "application/json")
                        .setBody(
                            """{"exists":true,"path":"$path","name":"$path","sizeBytes":12,"etag":"\"eh$rawCode\"","viewerKind":"html","mimeType":"text/html","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                        ),
                )
                server.enqueue(
                    MockResponse()
                        .setResponseCode(200)
                        .setHeader("ETag", "\"eh$rawCode\"")
                        .setHeader("Content-Type", "text/html; charset=utf-8")
                        .setBody("<p>safe</p>"),
                )
                server.enqueue(MockResponse().setResponseCode(rawCode))
                controller.openFile(path)
                val failedState = withTimeout(5_000L) {
                    controller.state.first { it.activePath == path && it.phase is FileViewerPhase.Failed }
                }
                assertTrue(failedState.phase is FileViewerPhase.Failed)
                assertEquals(FileViewerContent.None, failedState.content)
            }
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun headRawWithoutExpectedEtagFailsClosedOnMissingWeakOrEmptyEtag() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)

            server.enqueue(MockResponse().setResponseCode(200).setHeader("Content-Length", "10"))
            assertTrue(client.headRaw("proj-1", "a.md", expectedEtag = null) is FileViewerHttpResult.Conflict)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "W/\"e1\"")
                    .setHeader("Content-Length", "10"),
            )
            assertTrue(client.headRaw("proj-1", "a.md", expectedEtag = null) is FileViewerHttpResult.Conflict)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"\"")
                    .setHeader("Content-Length", "10"),
            )
            assertTrue(client.headRaw("proj-1", "a.md", expectedEtag = null) is FileViewerHttpResult.Conflict)
            server.takeRequest()

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setHeader("ETag", "\"e1\"")
                    .setHeader("Content-Length", "10"),
            )
            val okRes = client.headRaw("proj-1", "a.md", expectedEtag = null)
            assertTrue(okRes is FileViewerHttpResult.Success)
            assertEquals(10L to "\"e1\"", (okRes as FileViewerHttpResult.Success).value)
            server.takeRequest()
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun controllerOpenFile403CancelsInFlightGalleryLoad() = runBlocking {
        val root = Files.createTempDirectory("af-fv-gallery-race").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.contains("/gallery") -> MockResponse()
                        .setResponseCode(200)
                        .setHeader("Content-Type", "application/json")
                        .setBody(
                            """{"dir":"assets","truncated":false,"items":[{"index":0,"path":"assets/a.png","name":"a.png","sizeBytes":10,"etag":"\"e1\"","viewerKind":"image","mimeType":"image/png","isExecutable":false,"previewable":true,"maxPreviewBytes":1024}]}""",
                        )
                        .setBodyDelay(250, TimeUnit.MILLISECONDS)
                    path.contains("/meta") -> MockResponse().setResponseCode(403)
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val controller = FileViewerController("proj-1", client, store, scope, viewerId = "v-race")

            controller.loadGallery("assets")
            controller.openFile("secret.txt")
            withTimeout(5_000L) {
                controller.state.first { it.phase is FileViewerPhase.Forbidden }
            }
            delay(450L)
            assertTrue(controller.state.value.phase is FileViewerPhase.Forbidden)
            assertNull(controller.state.value.gallery)
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun csvExtraColumnsPreservedInColumnCountAndWidths() {
        val parsed = CsvRfc4180Parser.parse("a,b\n1,2,3") as CsvParseResult.Parsed
        val table = parsed.table
        assertEquals(listOf("a", "b"), table.headers)
        assertEquals(3, table.totalColumns)
        val columnCount = resolveTableColumnCount(table.headers.size, table.totalColumns, table.rows)
        assertEquals(3, columnCount)

        val widths = computeTableColumnWidths(
            headers = table.headers,
            rows = table.rows,
            columnCount = columnCount,
            minColWidth = 64.dp,
            trailingPadding = 4.dp,
            measureHeaderWidth = { text -> (text.length * 10).dp },
            measureCellWidth = { text -> if (text == "3") 180.dp else (text.length * 10).dp },
        )
        assertEquals(3, widths.size)
        assertEquals(184.dp, widths[2])
    }

    @Test
    fun clampScrollContentWidthDpBoundsHugeWidthsAcrossDensities() {
        for (densityValue in listOf(1f, 3f, 4f, 5f, 16f)) {
            val density = Density(densityValue)
            val expectedMax = with(density) { MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_PX.toDp() }
                .coerceAtMost(MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_DP)
            assertEquals(expectedMax, clampScrollContentWidthDp(500_000.dp, 320.dp, density))
            assertEquals(expectedMax, clampScrollContentWidthDp(Float.POSITIVE_INFINITY.dp, 320.dp, density))
            assertEquals(320.dp, clampScrollContentWidthDp(Float.NEGATIVE_INFINITY.dp, 320.dp, density))
            assertEquals(320.dp, clampScrollContentWidthDp(Float.NaN.dp, 320.dp, density))
            assertEquals(320.dp, clampScrollContentWidthDp(100.dp, 320.dp, density))
            val clampedPx = with(density) { clampScrollContentWidthDp(500_000.dp, 320.dp, density).toPx() }
            assertTrue(clampedPx <= MAX_HORIZONTAL_SCROLL_CONTENT_WIDTH_PX + 0.5f)
        }

        val normalDensity = Density(3f)
        assertEquals(20_000.dp, clampScrollContentWidthDp(500_000.dp, 20_000.dp, normalDensity))
    }

    @Test
    fun staleGalleryResponseAfter403OrOpenFileOrDisposeIsRejectedAtomically() = runBlocking {
        val sampleGallery = GalleryResponse(
            dir = "assets",
            items = listOf(
                GalleryItem(
                    index = 0,
                    path = "assets/a.png",
                    name = "a.png",
                    sizeBytes = 10,
                    etag = "\"e1\"",
                    viewerKind = ViewerKind.IMAGE,
                    mimeType = "image/png",
                    isExecutable = false,
                    previewable = true,
                    maxPreviewBytes = 1024,
                ),
            ),
        )
        val forbiddenState = FileViewerState(
            viewerId = "v-gen",
            phase = FileViewerPhase.Forbidden(),
        )
        assertNull(
            FileViewerStateReducer.applyGallery(
                state = forbiddenState,
                gallery = sampleGallery,
                capturedGalleryGeneration = 1L,
                currentGalleryGeneration = 1L,
            ).gallery,
        )
        assertNull(
            FileViewerStateReducer.applyGallery(
                state = FileViewerState(viewerId = "v-gen"),
                gallery = sampleGallery,
                capturedGalleryGeneration = 1L,
                currentGalleryGeneration = 2L,
            ).gallery,
        )

        val root = Files.createTempDirectory("af-fv-gallery-atomic").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val controller = FileViewerController("proj-1", client, store, scope, viewerId = "v-atomic")

            val capturedGenBefore403 = controller.currentGalleryGeneration()
            server.enqueue(MockResponse().setResponseCode(403))
            controller.openFile("secret.txt")
            withTimeout(5_000L) {
                controller.state.first { it.phase is FileViewerPhase.Forbidden }
            }
            assertTrue(controller.currentGalleryGeneration() > capturedGenBefore403)

            controller.applyGalleryIfCurrent(capturedGenBefore403, sampleGallery)
            assertNull(controller.state.value.gallery)
            controller.applyGalleryIfCurrent(controller.currentGalleryGeneration(), sampleGallery)
            assertNull(controller.state.value.gallery)

            val genBeforeDispose = controller.currentGalleryGeneration()
            controller.dispose()
            assertTrue(controller.currentGalleryGeneration() > genBeforeDispose)
            controller.applyGalleryIfCurrent(genBeforeDispose, sampleGallery)
            assertNull(controller.state.value.gallery)
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun selectWidestLineCandidatesReturnsTopDistinctPlusLongestByLength() {
        val dupWide = "가".repeat(20)
        val asciiLongest = "i".repeat(21)
        val lines = buildList {
            repeat(10) { add(dupWide) }
            add("나".repeat(19))
            add("다".repeat(18))
            add("라".repeat(17))
            add("마".repeat(16))
            add("바".repeat(15))
            add("사".repeat(14))
            add("아".repeat(13))
            add("자".repeat(12))
            add("차".repeat(11))
            add(asciiLongest)
        }
        val candidates = selectWidestLineCandidates(lines)
        assertEquals(9, candidates.size)
        assertTrue(candidates.contains(dupWide))
        assertTrue(candidates.contains("아".repeat(13)))
        assertFalse(candidates.contains("자".repeat(12)))
        assertTrue(candidates.contains(asciiLongest))
    }

    @Test
    fun partitionTableColumnsIntoPagesCoversAllColumnsWithinWidthCap() {
        val wideColumns = List(100) { 200.dp }
        val pages = partitionTableColumnsIntoPages(wideColumns, maxPageWidth = 16_000.dp)
        assertTrue(pages.size > 1)
        assertEquals(0, pages.first().first)
        assertEquals(99, pages.last().last)
        var expectedStart = 0
        for (range in pages) {
            assertEquals(expectedStart, range.first)
            assertTrue(range.first <= range.last)
            val pageSum = range.fold(0.dp) { acc, idx -> acc + wideColumns[idx] }
            assertTrue(pageSum <= 16_000.dp)
            expectedStart = range.last + 1
        }
        assertEquals(100, expectedStart)

        val smallColumns = List(5) { 120.dp }
        val singlePage = partitionTableColumnsIntoPages(smallColumns, maxPageWidth = 16_000.dp)
        assertEquals(listOf(0..4), singlePage)

        val paddedPages = partitionTableColumnsIntoPages(
            columnWidths = List(4) { 100.dp },
            maxPageWidth = 240.dp,
            columnGap = 12.dp,
            horizontalPadding = 16.dp,
        )
        assertEquals(listOf(0..1, 2..3), paddedPages)
        val paddedMaxCol = maxTableColumnWidthDp(240.dp, 16.dp)
        for (range in paddedPages) {
            val pageClampedWidths = range.map { 100.dp.coerceAtMost(paddedMaxCol) }
            assertTrue(computeTotalTableWidth(pageClampedWidths, 12.dp, 16.dp) <= 240.dp)
        }

        val oversizedWidths = listOf(16_000.dp, 200.dp)
        val oversizedSingleCol = partitionTableColumnsIntoPages(
            columnWidths = oversizedWidths,
            maxPageWidth = 16_000.dp,
            columnGap = 12.dp,
            horizontalPadding = 16.dp,
        )
        assertEquals(listOf(0..0, 1..1), oversizedSingleCol)
        val maxColWidth = maxTableColumnWidthDp(16_000.dp, 16.dp)
        for (range in oversizedSingleCol) {
            val pageClampedWidths = range.map { oversizedWidths[it].coerceAtMost(maxColWidth) }
            assertTrue(computeTotalTableWidth(pageClampedWidths, 12.dp, 16.dp) <= 16_000.dp)
        }

        val ultraWideWidths = listOf(20_000.dp, 200.dp)
        val ultraWidePages = partitionTableColumnsIntoPages(
            columnWidths = ultraWideWidths,
            maxPageWidth = 16_000.dp,
            columnGap = 12.dp,
            horizontalPadding = 16.dp,
        )
        assertEquals(listOf(0..0, 1..1), ultraWidePages)
        for (range in ultraWidePages) {
            val pageClampedWidths = range.map { ultraWideWidths[it].coerceAtMost(maxColWidth) }
            assertTrue(computeTotalTableWidth(pageClampedWidths, 12.dp, 16.dp) <= 16_000.dp)
        }

        val layout = computeTableColumnLayout(
            headers = listOf("wide", "normal"),
            rows = listOf(listOf("w", "n")),
            maxColWidth = maxColWidth,
            measureHeaderWidth = { 20.dp },
            measureCellWidth = { text -> if (text == "w") 20_000.dp else 80.dp },
        )
        assertEquals(maxColWidth, layout.widths[0])
        assertEquals(setOf(0), layout.wrappedColumnIndices)
        assertTrue(computeTotalTableWidth(listOf(layout.widths[0]), 12.dp, 16.dp) <= 16_000.dp)

        assertTrue(partitionTableColumnsIntoPages(emptyList(), maxPageWidth = 16_000.dp).isEmpty())
    }

    @Test
    fun concurrentLoadGalleryDuringFile403NeverSkipsForbidden() = runBlocking {
        val root = Files.createTempDirectory("af-fv-r2-file403").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val galleryResponded = CountDownLatch(1)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.contains("/meta") -> MockResponse().setResponseCode(403)
                    path.contains("/gallery") -> {
                        galleryResponded.countDown()
                        MockResponse()
                            .setResponseCode(200)
                            .setHeader("Content-Type", "application/json")
                            .setBody(
                                """{"dir":"assets","truncated":false,"items":[{"index":0,"path":"assets/a.png","name":"a.png","sizeBytes":10,"etag":"\"e1\"","viewerKind":"image","mimeType":"image/png","isExecutable":false,"previewable":true,"maxPreviewBytes":1024}]}""",
                            )
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val shareFile = store.createShareCopy("shared.pdf", byteArrayOf(7))
            val galleryDispatched = CountDownLatch(1)
            val galleryDispatchedOk = AtomicBoolean(false)
            val galleryBlockedObserved = AtomicBoolean(false)
            val triggered = AtomicBoolean(false)
            lateinit var controller: FileViewerController
            var galleryThread: Thread? = null
            controller = FileViewerController(
                projectId = "proj-1",
                client = client,
                tempStore = store,
                scope = scope,
                viewerId = "v-r2-file403",
                onRevokeShare = { _, _ ->
                    if (triggered.compareAndSet(false, true)) {
                        galleryThread = Thread {
                            galleryDispatched.countDown()
                            controller.loadGallery("assets")
                        }.apply { start() }
                        galleryDispatchedOk.set(galleryDispatched.await(2, TimeUnit.SECONDS))
                        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(2)
                        while (galleryThread?.isAlive == true &&
                            galleryThread?.state != Thread.State.BLOCKED &&
                            System.nanoTime() < deadline
                        ) {
                            Thread.yield()
                        }
                        galleryBlockedObserved.set(galleryThread?.state == Thread.State.BLOCKED)
                    }
                },
            )
            controller.registerShareCopy(null, shareFile)

            controller.openFile("secret.txt")
            val forbiddenState = withTimeout(5_000L) {
                controller.state.first { it.phase is FileViewerPhase.Forbidden }
            }
            assertTrue(galleryDispatchedOk.get())
            assertTrue(galleryBlockedObserved.get())
            assertFalse(shareFile.exists())
            assertNull(forbiddenState.gallery)
            assertTrue(galleryResponded.await(5, TimeUnit.SECONDS))
            galleryThread?.join(5_000L)
            assertEquals(false, galleryThread?.isAlive)
            withTimeout(5_000L) {
                scope.coroutineContext.job.children.toList().joinAll()
            }
            assertTrue(controller.state.value.phase is FileViewerPhase.Forbidden)
            assertNull(controller.state.value.gallery)
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun concurrentOpenFileDuringGallery403NeverCancelsNewLoadJob() = runBlocking {
        val root = Files.createTempDirectory("af-fv-r2-gallery403").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.contains("/gallery") -> MockResponse().setResponseCode(403)
                    path.contains("/meta") && path.contains("new-file.txt") -> MockResponse()
                        .setResponseCode(200)
                        .setHeader("Content-Type", "application/json")
                        .setBody(
                            """{"exists":true,"path":"new-file.txt","name":"new-file.txt","sizeBytes":13,"etag":"\"en1\"","viewerKind":"code","mimeType":"text/plain","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                        )
                        .setBodyDelay(100, TimeUnit.MILLISECONDS)
                    path.contains("/raw") && path.contains("new-file.txt") -> MockResponse()
                        .setResponseCode(200)
                        .setHeader("ETag", "\"en1\"")
                        .setBody("fresh-content")
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val shareFile = store.createShareCopy("shared.pdf", byteArrayOf(8))
            val openFileDispatched = CountDownLatch(1)
            val openFileDispatchedOk = AtomicBoolean(false)
            val triggered = AtomicBoolean(false)
            lateinit var controller: FileViewerController
            var openFileThread: Thread? = null
            controller = FileViewerController(
                projectId = "proj-1",
                client = client,
                tempStore = store,
                scope = scope,
                viewerId = "v-r2-gallery403",
                onRevokeShare = { _, _ ->
                    if (triggered.compareAndSet(false, true)) {
                        openFileThread = Thread {
                            openFileDispatched.countDown()
                            controller.openFile("new-file.txt")
                        }.apply { start() }
                        openFileDispatchedOk.set(openFileDispatched.await(2, TimeUnit.SECONDS))
                        Thread.sleep(50L)
                    }
                },
            )
            controller.registerShareCopy(null, shareFile)

            controller.loadGallery("")
            openFileThread?.join(5_000L)
            val readyState = withTimeout(5_000L) {
                controller.state.first { it.activePath == "new-file.txt" && it.phase == FileViewerPhase.Ready }
            }
            withTimeout(5_000L) {
                scope.coroutineContext.job.children.toList().joinAll()
            }
            assertTrue(openFileDispatchedOk.get())
            assertFalse(shareFile.exists())
            assertEquals(FileViewerContent.TextPayload("fresh-content"), readyState.content)
        } finally {
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun staleGallery403DoesNotCancelNewerOpenFile() = runBlocking {
        val root = Files.createTempDirectory("af-fv-r2-stale-g403").toFile()
        val server = MockWebServer()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val galleryDispatched = CountDownLatch(1)
        val allowGalleryResponse = CountDownLatch(1)
        val allowGalleryResponseOk = AtomicBoolean(false)
        val rawDispatched = CountDownLatch(1)
        val allowRawResponse = CountDownLatch(1)
        val allowRawResponseOk = AtomicBoolean(false)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.path.orEmpty()
                return when {
                    path.contains("/gallery") -> {
                        galleryDispatched.countDown()
                        allowGalleryResponseOk.set(allowGalleryResponse.await(5, TimeUnit.SECONDS))
                        MockResponse().setResponseCode(403)
                    }
                    path.contains("/meta") && path.contains("keep.txt") -> MockResponse()
                        .setResponseCode(200)
                        .setHeader("Content-Type", "application/json")
                        .setBody(
                            """{"exists":true,"path":"keep.txt","name":"keep.txt","sizeBytes":5,"etag":"\"ek1\"","viewerKind":"code","mimeType":"text/plain","isExecutable":false,"previewable":true,"maxPreviewBytes":1048576}""",
                        )
                    path.contains("/raw") && path.contains("keep.txt") -> {
                        rawDispatched.countDown()
                        allowRawResponseOk.set(allowRawResponse.await(5, TimeUnit.SECONDS))
                        MockResponse()
                            .setResponseCode(200)
                            .setHeader("ETag", "\"ek1\"")
                            .setBody("fresh")
                    }
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val registry = ActiveHostRegistry()
            registry.update(server.url("/").toString().trimEnd('/'), "tok", "local-1")
            val okHttp = OkHttpClient.Builder().addInterceptor(DynamicHostInterceptor(registry)).build()
            val client = FileViewerClient(okHttp)
            val store = FileViewerTempStore(root)
            val controller = FileViewerController("proj-1", client, store, scope, viewerId = "v-r2-stale-g403")

            controller.loadGallery("assets")
            assertTrue(galleryDispatched.await(5, TimeUnit.SECONDS))
            val galleryJob = scope.coroutineContext.job.children.single()

            controller.openFile("keep.txt")
            assertTrue(rawDispatched.await(5, TimeUnit.SECONDS))
            allowGalleryResponse.countDown()
            withTimeout(5_000L) { galleryJob.join() }
            assertTrue(allowGalleryResponseOk.get())
            assertFalse(controller.state.value.phase is FileViewerPhase.Forbidden)

            allowRawResponse.countDown()
            withTimeout(5_000L) {
                scope.coroutineContext.job.children.toList().joinAll()
            }
            assertTrue(allowRawResponseOk.get())
            val finalState = controller.state.value
            assertEquals("keep.txt", finalState.activePath)
            assertEquals(FileViewerPhase.Ready, finalState.phase)
            assertEquals(FileViewerContent.TextPayload("fresh"), finalState.content)
        } finally {
            allowGalleryResponse.countDown()
            allowRawResponse.countDown()
            scope.cancel()
            server.shutdown()
            root.deleteRecursively()
        }
    }

    @Test
    fun codeSearchThresholdAndExactMatchParityBetweenSmallAndLargeDocs() = runTest {
        val belowLineThreshold = List(CODE_SEARCH_ASYNC_LINE_THRESHOLD - 1) { "line $it" }
        val atLineThreshold = List(CODE_SEARCH_ASYNC_LINE_THRESHOLD) { "line $it" }
        val belowCharThreshold = listOf("a".repeat(CODE_SEARCH_ASYNC_CHAR_THRESHOLD - 1))
        val atCharThreshold = listOf("a".repeat(CODE_SEARCH_ASYNC_CHAR_THRESHOLD))
        val twoLineBelowThresholdText = "a".repeat(CODE_SEARCH_ASYNC_CHAR_THRESHOLD - 3) + "\na"
        val twoLineAtThresholdText = "a".repeat(CODE_SEARCH_ASYNC_CHAR_THRESHOLD - 2) + "\na"
        val twoLineBelowThresholdLines = twoLineBelowThresholdText.split('\n')
        val twoLineAtThresholdLines = twoLineAtThresholdText.split('\n')

        assertEquals(CODE_SEARCH_ASYNC_CHAR_THRESHOLD - 1, twoLineBelowThresholdText.length)
        assertEquals(CODE_SEARCH_ASYNC_CHAR_THRESHOLD, twoLineAtThresholdText.length)
        assertEquals(CODE_SEARCH_ASYNC_CHAR_THRESHOLD - 1, twoLineAtThresholdLines.sumOf { it.length })

        assertFalse(shouldSearchCodeLinesAsync(emptyList()))
        assertFalse(shouldSearchCodeLinesAsync(belowLineThreshold))
        assertTrue(shouldSearchCodeLinesAsync(atLineThreshold))
        assertFalse(shouldSearchCodeLinesAsync(belowCharThreshold))
        assertTrue(shouldSearchCodeLinesAsync(atCharThreshold))
        assertFalse(shouldSearchCodeLinesAsync(twoLineBelowThresholdLines))
        assertFalse(shouldSearchCodeLinesAsync(twoLineBelowThresholdLines, twoLineBelowThresholdText.length))
        assertTrue(shouldSearchCodeLinesAsync(twoLineAtThresholdLines))
        assertTrue(shouldSearchCodeLinesAsync(twoLineAtThresholdLines, twoLineAtThresholdText.length))

        val smallDoc = listOf(
            "Alpha start",
            "plain text",
            "beta 한글 alpha",
            "last ALPHA",
        )
        val expectedSmall = listOf(0, 2, 3)
        assertEquals(expectedSmall, findMatchingCodeLines(smallDoc, "alpha"))
        assertEquals(expectedSmall, searchCodeLines(smallDoc, "AlPhA", dispatcher = Dispatchers.Default))
        assertEquals(emptyList<Int>(), findMatchingCodeLines(smallDoc, "   "))
        assertEquals(emptyList<Int>(), searchCodeLines(smallDoc, "", dispatcher = Dispatchers.Default))
        assertEquals(emptyList<Int>(), searchCodeLines(emptyList(), "alpha", dispatcher = Dispatchers.Default))

        val largeDoc = List(1_200) { idx ->
            when {
                idx == 0 || idx == 63 || idx == 64 || idx == 511 || idx == 1_199 -> "Target_Row_$idx"
                else -> "filler line $idx"
            }
        }
        assertTrue(shouldSearchCodeLinesAsync(largeDoc))
        val expectedLarge = listOf(0, 63, 64, 511, 1_199)
        assertEquals(expectedLarge, findMatchingCodeLines(largeDoc, "target_row"))
        assertEquals(expectedLarge, searchCodeLines(largeDoc, "TARGET_ROW", dispatcher = Dispatchers.Default))
    }

    @Test
    fun codeSearchStopsCooperativelyOnJobCancelAndPreventsStalePublish() = runBlocking {
        val largeDoc = List(2_000) { idx ->
            when {
                idx % 500 == 0 -> "alpha row $idx"
                idx % 333 == 0 -> "beta row $idx"
                idx == 42 || idx == 1_024 || idx == 1_999 -> "final match $idx"
                else -> "content line $idx"
            }
        }

        val checkCount = AtomicInteger(0)
        val cancelableJob = Job()
        var cancelledThrown = false
        try {
            findMatchingCodeLines(
                lines = largeDoc,
                query = "alpha",
                checkInterval = 32,
                onCancellationCheck = {
                    val count = checkCount.incrementAndGet()
                    if (count == 3) {
                        cancelableJob.cancel()
                    }
                    cancelableJob.ensureActive()
                },
            )
        } catch (_: CancellationException) {
            cancelledThrown = true
        }
        assertTrue(cancelledThrown)
        assertEquals(3, checkCount.get())

        val staleChecks = AtomicInteger(0)
        val staleMidScanEntered = CompletableDeferred<Unit>()
        val releaseStaleScan = CountDownLatch(1)
        val staleReleased = AtomicBoolean(false)
        val staleCancelled = AtomicBoolean(false)
        val staleResult = AtomicReference<List<Int>?>(null)
        val latestPublished = AtomicReference<Pair<String, List<Int>>?>(null)
        val publishedQueries = Collections.synchronizedList(mutableListOf<String>())

        val staleSearchJob = launch {
            try {
                val found = searchCodeLines(
                    lines = largeDoc,
                    query = "alpha",
                    dispatcher = Dispatchers.Default,
                    checkInterval = 32,
                    onProgressCheck = {
                        if (staleChecks.incrementAndGet() == 2) {
                            staleMidScanEntered.complete(Unit)
                            staleReleased.set(releaseStaleScan.await(5, TimeUnit.SECONDS))
                        }
                    },
                )
                staleResult.set(found)
                latestPublished.set("alpha" to found)
                publishedQueries.add("alpha")
            } catch (_: CancellationException) {
                staleCancelled.set(true)
            }
        }

        try {
            withTimeout(5_000L) { staleMidScanEntered.await() }
            staleSearchJob.cancel()

            val latestSearchJob = launch {
                val found = searchCodeLines(
                    lines = largeDoc,
                    query = "final match",
                    dispatcher = Dispatchers.Default,
                    checkInterval = 32,
                )
                latestPublished.set("final match" to found)
                publishedQueries.add("final match")
            }
            withTimeout(5_000L) { latestSearchJob.join() }
        } finally {
            releaseStaleScan.countDown()
        }

        withTimeout(5_000L) { staleSearchJob.join() }
        assertTrue(staleReleased.get())
        assertTrue(staleCancelled.get())
        assertNull(staleResult.get())
        assertEquals(2, staleChecks.get())
        assertEquals(listOf("final match"), publishedQueries.toList())
        assertEquals("final match" to listOf(42, 1_024, 1_999), latestPublished.get())
    }

    @Test
    fun codeSearchConvergesOnFinalQueryAcrossRapidQueuedQueries() = runTest {
        val largeDoc = List(2_000) { idx ->
            when {
                idx % 500 == 0 -> "alpha row $idx"
                idx % 333 == 0 -> "beta row $idx"
                idx == 42 || idx == 1_024 || idx == 1_999 -> "final match $idx"
                else -> "content line $idx"
            }
        }

        val searchDispatcher = StandardTestDispatcher(testScheduler)
        val latestPublished = AtomicReference<Pair<String, List<Int>>?>(null)
        val publishedQueries = mutableListOf<String>()
        var activeSearchJob: Job? = null
        val rapidQueries = listOf("alpha", "beta", "gamma", "final match")
        for (q in rapidQueries) {
            activeSearchJob?.cancel()
            activeSearchJob = launch {
                val found = searchCodeLines(
                    lines = largeDoc,
                    query = q,
                    dispatcher = searchDispatcher,
                )
                latestPublished.set(q to found)
                publishedQueries.add(q)
            }
        }
        advanceUntilIdle()
        activeSearchJob?.join()

        assertEquals(listOf("final match"), publishedQueries)
        assertEquals("final match" to listOf(42, 1_024, 1_999), latestPublished.get())
    }
}
