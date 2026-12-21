package termfaro.kodify.vip

import android.annotation.SuppressLint
import android.util.Base64
import android.webkit.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import androidx.webkit.WebViewAssetLoader
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel

@SuppressLint("SetJavaScriptEnabled")
@Composable
fun TerminalWebView(model: TermfaroViewModel, modifier: Modifier, visible: Boolean) {
    val ready = remember { CompletableDeferred<Unit>() }
    val acknowledgements = remember { Channel<Int>(1) }
    val sequence = remember { AtomicInteger() }
    var webView by remember { mutableStateOf<WebView?>(null) }
    val output = remember { model.output() }
    val sessionToken = remember { model.sessionToken.value }
    fun renderingFailed() {
        val failure = IllegalStateException("离线终端资源或脚本加载失败")
        ready.completeExceptionally(failure)
        acknowledgements.close(failure)
    }
    LaunchedEffect(output) {
        try {
            ready.await()
            if (output != null)
                for (bytes in output) {
                    val id = sequence.incrementAndGet()
                    val encoded = Base64.encodeToString(bytes, Base64.NO_WRAP)
                    webView?.evaluateJavascript("window.receive($id,'$encoded')", null)
                    check(acknowledgements.receive() == id) { "终端输出确认序号错误" }
                }
        } catch (failure: Exception) {
            if (!isActive) throw failure
            model.error.value = "终端显示失败：${failure.message}"
        }
    }
    AndroidView(
        modifier = modifier,
        factory = { context ->
            WebView(context).apply {
                settings.javaScriptEnabled = true
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.blockNetworkLoads = true
                settings.domStorageEnabled = false
                settings.cacheMode = WebSettings.LOAD_NO_CACHE
                settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                settings.setSupportMultipleWindows(false)
                val assets =
                    WebViewAssetLoader.Builder()
                        .addPathHandler("/assets/", WebViewAssetLoader.AssetsPathHandler(context))
                        .build()
                webViewClient =
                    object : WebViewClient() {
                        override fun shouldInterceptRequest(
                            view: WebView,
                            request: WebResourceRequest,
                        ): WebResourceResponse? {
                            return assets.shouldInterceptRequest(request.url)
                                ?: WebResourceResponse(
                                    "text/plain",
                                    "UTF-8",
                                    403,
                                    "Blocked",
                                    emptyMap(),
                                    java.io.ByteArrayInputStream(ByteArray(0)),
                                )
                        }

                        override fun shouldOverrideUrlLoading(
                            view: WebView,
                            request: WebResourceRequest,
                        ) = true

                        override fun onReceivedError(
                            view: WebView,
                            request: WebResourceRequest,
                            error: WebResourceError,
                        ) {
                            if (
                                request.isForMainFrame ||
                                    request.url.path?.startsWith("/assets/terminal/") == true
                            )
                                renderingFailed()
                        }
                    }
                addJavascriptInterface(
                    object {
                        @JavascriptInterface
                        fun ready() {
                            ready.complete(Unit)
                        }

                        @JavascriptInterface
                        fun input(data: String) {
                            model.input(data.toByteArray(Charsets.UTF_8), sessionToken)
                        }

                        @JavascriptInterface
                        fun binary(data: String) {
                            model.input(
                                ByteArray(data.length) { data[it].code.toByte() },
                                sessionToken,
                            )
                        }

                        @JavascriptInterface
                        fun resize(cols: Int, rows: Int) {
                            model.resize(cols, rows, sessionToken)
                        }

                        @JavascriptInterface
                        fun ack(id: Int) {
                            acknowledgements.trySend(id)
                        }

                        @JavascriptInterface
                        fun failed() {
                            renderingFailed()
                        }
                    },
                    "Termfaro",
                )
                webView = this
                loadUrl("https://appassets.androidplatform.net/assets/terminal/index.html")
            }
        },
        update = {
            it.visibility = if (visible) android.view.View.VISIBLE else android.view.View.INVISIBLE
        },
    )
    DisposableEffect(Unit) {
        onDispose {
            webView?.apply {
                removeJavascriptInterface("Termfaro")
                stopLoading()
                destroy()
            }
            webView = null
            acknowledgements.close()
        }
    }
}
