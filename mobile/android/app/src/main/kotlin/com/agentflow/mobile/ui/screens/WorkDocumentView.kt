package com.agentflow.mobile.ui.screens

import android.content.Context
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentflow.mobile.core.designsystem.components.MarkdownText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.WorkDocument
import com.agentflow.mobile.core.model.WorkDocumentFormat
import com.agentflow.mobile.ui.components.SheetHeaderBar

private val PREVIEW_HEIGHT = 240.dp

private const val LOCKED_POLICY =
    "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; form-action 'none'; base-uri 'none'"

@Composable
internal fun WorkDocumentView(document: WorkDocument, title: String) {
    if (document.format == WorkDocumentFormat.MARKDOWN) {
        MarkdownText(document.content, Modifier.fillMaxWidth().testTag("work-document"))
        return
    }
    val tokens = AgentFlowTokens.colors
    var failed by remember(document) { mutableStateOf(false) }
    var raw by rememberSaveable(document.content) { mutableStateOf(false) }
    var full by rememberSaveable(document.content) { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().testTag("work-document"), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        if (failed) Text("그리지 못해서 원문을 보여 줘요.", style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
        if (raw || failed) {
            SelectionContainer {
                Text(
                    document.content,
                    Modifier.testTag("work-document-source"),
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                )
            }
        } else {
            val shape = RoundedCornerShape(AgentFlowRadius.md)
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(PREVIEW_HEIGHT)
                    .clip(shape)
                    .border(AgentFlowBorder.hairline, tokens.line, shape)
                    .clearAndSetSemantics { contentDescription = "$title 미리보기" },
            ) {
                LockedDocument(document, Modifier.fillMaxSize()) { failed = true }
            }
        }
        if (!failed) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                if (!raw) TextButton({ full = true }, Modifier.testTag("work-document-full")) { Text("크게 보기") }
                TextButton({ raw = !raw }, Modifier.testTag("work-document-raw")) { Text(if (raw) "그림으로 보기" else "원문 보기") }
            }
        }
    }
    if (full && !failed) {
        Dialog(onDismissRequest = { full = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
            Surface(Modifier.fillMaxSize(), color = tokens.bg) {
                Column(Modifier.safeDrawingPadding()) {
                    SheetHeaderBar(title = title, onClose = { full = false })
                    LockedDocument(document, Modifier.fillMaxWidth().weight(1f)) { failed = true }
                }
            }
        }
    }
}

@Composable
private fun LockedDocument(document: WorkDocument, modifier: Modifier, onFailure: () -> Unit) {
    val context = LocalContext.current
    val fail by rememberUpdatedState(onFailure)
    key(document) {
        val view = remember { runCatching { lockedWebView(context, document) { fail() } }.getOrNull() }
        if (view == null) {
            LaunchedEffect(Unit) { fail() }
        } else {
            AndroidView(factory = { view }, modifier = modifier, onRelease = WebView::destroy)
        }
    }
}

internal fun lockedPage(document: WorkDocument): String =
    """<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="$LOCKED_POLICY">""" +
        """<meta name="viewport" content="width=device-width,initial-scale=1"><style>svg,img{max-width:100%;height:auto}</style></head>""" +
        """<body>${document.content}</body></html>"""

internal fun lockedWebView(context: Context, document: WorkDocument, onGone: () -> Unit): WebView = WebView(context).apply {
    settings.apply {
        javaScriptEnabled = false
        javaScriptCanOpenWindowsAutomatically = false
        setSupportMultipleWindows(false)
        blockNetworkLoads = true
        allowFileAccess = false
        allowContentAccess = false
        domStorageEnabled = false
        setGeolocationEnabled(false)
        builtInZoomControls = true
        displayZoomControls = false
    }
    webViewClient = LockedWebViewClient(onGone)
    loadDataWithBaseURL(null, lockedPage(document), "text/html", "utf-8", null)
}

internal class LockedWebViewClient(private val onGone: () -> Unit) : WebViewClient() {
    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean = true

    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? =
        if (request.url.scheme == "data") null else WebResourceResponse("text/plain", "utf-8", ByteArray(0).inputStream())

    override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        onGone()
        return true
    }
}
