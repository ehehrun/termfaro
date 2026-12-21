package termfaro.kodify.vip

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.ImageAnalysis
import androidx.camera.view.CameraController
import androidx.camera.view.LifecycleCameraController
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.*
import com.google.zxing.common.HybridBinarizer
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

internal fun qrLuminance(
    buffer: ByteBuffer,
    rowStride: Int,
    pixelStride: Int,
    left: Int,
    top: Int,
    width: Int,
    height: Int,
): ByteArray {
    val input = buffer.duplicate()
    val origin = input.position()
    val luminance = ByteArray(width * height)
    for (y in 0 until height) {
        val offset = origin + (top + y) * rowStride + left * pixelStride
        if (pixelStride == 1) {
            input.position(offset)
            input.get(luminance, y * width, width)
        } else
            for (x in 0 until width) luminance[y * width + x] = input.get(offset + x * pixelStride)
    }
    return luminance
}

sealed interface ImportState {
    data class Scanning(val id: String = java.util.UUID.randomUUID().toString()) : ImportState

    data object Connecting : ImportState

    data class Waiting(val code: String) : ImportState

    data class Review(val code: String, val preview: ImportPreview) : ImportState

    data object Committing : ImportState

    data class Done(val summary: String, val warning: String) : ImportState

    data class Failed(val message: String) : ImportState
}

@Composable
fun ImportScreen(model: TermfaroViewModel) {
    val state by model.importState.collectAsState()
    val current = state ?: return
    Dialog(
        onDismissRequest = { model.cancelImport() },
        properties =
            DialogProperties(
                usePlatformDefaultWidth = false,
                dismissOnBackPress = current != ImportState.Committing,
                dismissOnClickOutside = false,
            ),
    ) {
        Surface(Modifier.fillMaxSize()) {
            Column(
                Modifier.fillMaxSize().safeDrawingPadding().imePadding().padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text("扫码导入", style = MaterialTheme.typography.titleLarge)
                    TextButton(
                        enabled = current != ImportState.Committing,
                        onClick = { model.cancelImport() },
                    ) {
                        Text(if (current is ImportState.Done) "完成" else "取消")
                    }
                }
                when (current) {
                    is ImportState.Scanning ->
                        key(current.id) {
                            QrScanner(
                                { model.scannedTransfer(it, current.id) },
                                { model.scannerFailed(it, current.id) },
                                Modifier.weight(1f),
                            )
                        }
                    ImportState.Connecting -> {
                        Text("正在连接电脑…")
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                    }
                    is ImportState.Waiting -> {
                        Code(current.code)
                        Text("请核对电脑显示的验证码，确认相同后在电脑允许发送。二维码不包含密码或私钥。")
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                    }
                    is ImportState.Review ->
                        ImportReview(
                            current,
                            { code, local -> model.confirmImport(code, local) },
                            Modifier.weight(1f),
                        )
                    ImportState.Committing -> {
                        Text("正在加密保存到本机…")
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                    }
                    is ImportState.Done -> {
                        Text("导入已完成", style = MaterialTheme.typography.titleMedium)
                        Text(current.summary)
                        if (current.warning.isNotEmpty())
                            Text(current.warning, color = MaterialTheme.colorScheme.error)
                    }
                    is ImportState.Failed -> {
                        Text(current.message, color = MaterialTheme.colorScheme.error)
                        TextButton(
                            onClick = {
                                model.cancelImport()
                                model.openImport()
                            }
                        ) {
                            Text("重新扫码")
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Code(code: String) {
    SelectionContainer { Text(code, style = MaterialTheme.typography.headlineLarge) }
}

@Composable
private fun ImportReview(
    review: ImportState.Review,
    confirm: (Boolean, Boolean) -> Unit,
    modifier: Modifier,
) {
    var checkedCode by remember(review) { mutableStateOf(false) }
    var checkedLocal by remember(review) { mutableStateOf(false) }
    val preview = review.preview
    val credentials =
        remember(preview) {
            (preview.credentialsToInsert + preview.localCredentials).associateBy { it.id }
        }
    LazyColumn(
        modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        item {
            Code(review.code)
            Row {
                Checkbox(checkedCode, { checkedCode = it })
                Text("我已核对电脑上的验证码相同", Modifier.padding(top = 12.dp))
            }
            Text("新增 ${preview.newHosts} 个主机、${preview.newCredentials} 项凭据。")
            Text("按已有 ID 跳过 ${preview.skippedHosts} 个主机、${preview.skippedCredentials} 项凭据。")
        }
        items(preview.hostsToInsert, key = { "host:" + it.id }) { host ->
            val bound = host.credentialId?.let(credentials::get)
            Card(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(12.dp)) {
                    Text(host.name, style = MaterialTheme.typography.titleMedium)
                    SelectionContainer {
                        Text(
                            "${host.hostname}:${host.port}\n登录账户：${if(bound?.kind=="password")bound.username else host.username}"
                        )
                    }
                    Text(
                        "绑定凭据：${bound?.name ?: host.credentialId ?: "无"}",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        }
        items(preview.credentialsToInsert, key = { "credential:" + it.id }) {
            Text("凭据：${it.name} · ${if(it.kind=="password")"密码 / ${it.username}" else "SSH 私钥"}")
        }
        items(preview.warnings) {
            Text(
                it,
                color = MaterialTheme.colorScheme.error,
                style = MaterialTheme.typography.bodySmall,
            )
        }
        if (preview.localCredentials.isNotEmpty()) {
            item { Text("新主机将使用以下本机已有凭据") }
            items(preview.localCredentials, key = { "local:" + it.id }) {
                Text(
                    if (it.kind == "password") "${it.name} · 密码 / ${it.username} · ${it.id}"
                    else "${it.name} · SSH 私钥 · ${it.id}",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            item {
                Row {
                    Checkbox(checkedLocal, { checkedLocal = it })
                    Text("我确认使用上述本机凭据", Modifier.padding(top = 12.dp))
                }
            }
        }
        item {
            Button(
                enabled = checkedCode && (preview.localCredentials.isEmpty() || checkedLocal),
                onClick = { confirm(checkedCode, checkedLocal) },
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("确认导入本机")
            }
        }
    }
}

@Composable
private fun QrScanner(found: (String) -> Unit, failed: (String) -> Unit, modifier: Modifier) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    var granted by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED
        )
    }
    val permission =
        rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
            granted = it
        }
    if (!granted) {
        LaunchedEffect(Unit) { permission.launch(Manifest.permission.CAMERA) }
        Column(modifier) {
            Text("使用相机扫描电脑上的 Termfaro 配对二维码。")
            Button(onClick = { permission.launch(Manifest.permission.CAMERA) }) { Text("允许相机并扫码") }
        }
        return
    }
    val executor = remember { Executors.newSingleThreadExecutor() }
    val accepted = remember { AtomicBoolean(false) }
    val controller = remember { LifecycleCameraController(context) }
    val reader = remember {
        MultiFormatReader().apply {
            setHints(
                mapOf(
                    DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                    DecodeHintType.CHARACTER_SET to "UTF-8",
                )
            )
        }
    }
    val onFound by rememberUpdatedState(found)
    val onFailed by rememberUpdatedState(failed)
    DisposableEffect(controller, owner) {
        controller.setEnabledUseCases(CameraController.IMAGE_ANALYSIS)
        controller.imageAnalysisBackpressureStrategy = ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST
        controller.setImageAnalysisAnalyzer(executor) { image ->
            try {
                if (!accepted.get()) {
                    val crop = image.cropRect
                    val plane = image.planes[0]
                    val width = crop.width()
                    val height = crop.height()
                    val luminance =
                        qrLuminance(
                            plane.buffer,
                            plane.rowStride,
                            plane.pixelStride,
                            crop.left,
                            crop.top,
                            width,
                            height,
                        )
                    val source =
                        PlanarYUVLuminanceSource(
                            luminance,
                            width,
                            height,
                            0,
                            0,
                            width,
                            height,
                            false,
                        )
                    val decoded = reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
                    if (accepted.compareAndSet(false, true))
                        ContextCompat.getMainExecutor(context).execute { onFound(decoded) }
                }
            } catch (_: NotFoundException) {
                /* A frame without a QR code is expected. */
            } catch (failure: Exception) {
                if (accepted.compareAndSet(false, true))
                    ContextCompat.getMainExecutor(context).execute {
                        onFailed(failure.message ?: "扫码失败")
                    }
            } finally {
                reader.reset()
                image.close()
            }
        }
        try {
            controller.bindToLifecycle(owner)
        } catch (failure: Exception) {
            onFailed(failure.message ?: "无法打开相机")
        }
        onDispose {
            accepted.set(true)
            controller.clearImageAnalysisAnalyzer()
            controller.unbind()
            executor.shutdown()
        }
    }
    AndroidView(
        modifier = modifier.fillMaxWidth(),
        factory = { PreviewView(it).apply { this.controller = controller } },
    )
}
