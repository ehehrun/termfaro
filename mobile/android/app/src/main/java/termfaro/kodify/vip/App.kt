package termfaro.kodify.vip

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import java.security.MessageDigest
import java.util.Base64
import java.util.UUID
import kotlinx.coroutines.launch

private val colors =
    lightColorScheme(
        primary = Color(0xFF38785B),
        onPrimary = Color.White,
        background = Color(0xFFF4F5F5),
        surface = Color(0xFFF4F5F5),
        surfaceContainer = Color(0xFFE9EBEB),
    )

@Composable
fun TermfaroApp(model: TermfaroViewModel) {
    MaterialTheme(colorScheme = colors) {
        val workspace by model.workspace.collectAsState()
        val credentials by model.credentials.collectAsState()
        val error by model.error.collectAsState()
        val active by model.activeHost.collectAsState()
        val busy by model.busy.collectAsState()
        val sessionToken by model.sessionToken.collectAsState()
        var page by remember { mutableStateOf("hosts") }
        var hostDraft by remember { mutableStateOf<Host?>(null) }
        var credentialDraft by remember { mutableStateOf<Credential?>(null) }
        var delete by remember { mutableStateOf<Pair<String, String>?>(null) }
        var menu by remember { mutableStateOf(false) }
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().safeDrawingPadding().imePadding()) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Image(
                        painter = painterResource(R.drawable.ic_termfaro),
                        contentDescription = null,
                        modifier = Modifier.size(28.dp),
                    )
                    Text(
                        "Termfaro",
                        Modifier.weight(1f).padding(start = 8.dp),
                        style = MaterialTheme.typography.titleLarge,
                    )
                    TextButton(
                        enabled = !busy && workspace != null,
                        onClick = { model.openImport() },
                    ) {
                        Text("扫码导入")
                    }
                    if (active != null)
                        TextButton(onClick = { model.disconnect() }) { Text("关闭连接") }
                    else
                        Box {
                            TextButton(onClick = { menu = true }) { Text("菜单") }
                            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                listOf("hosts" to "主机", "credentials" to "凭据库", "trust" to "已知主机")
                                    .forEach { (id, label) ->
                                        DropdownMenuItem(
                                            text = { Text(label) },
                                            onClick = {
                                                page = id
                                                menu = false
                                                if (id == "trust") model.loadTrust()
                                            },
                                        )
                                    }
                            }
                        }
                }
                HorizontalDivider()
                if (active != null)
                    key(sessionToken) {
                        SessionScreen(model, checkNotNull(active), Modifier.weight(1f))
                    }
                else if (workspace == null)
                    Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                        if (busy) LighthouseSpinner() else Text("无法读取加密数据，请检查错误信息。")
                    }
                else if (page == "trust") KnownHostsScreen(model, Modifier.weight(1f))
                else {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            if (page == "hosts") "主机" else "凭据库",
                            Modifier.weight(1f),
                            style = MaterialTheme.typography.titleMedium,
                        )
                        FilledTonalButton(
                            enabled = !busy,
                            onClick = {
                                if (page == "hosts")
                                    hostDraft =
                                        Host(
                                            UUID.randomUUID().toString(),
                                            "",
                                            "",
                                            22,
                                            "",
                                            "",
                                            emptyList(),
                                            "",
                                            proxyJump = "",
                                            note = "",
                                            favorite = false,
                                        )
                                else
                                    credentialDraft =
                                        Credential("password", UUID.randomUUID().toString(), "", "")
                            },
                        ) {
                            Text("＋ 新建")
                        }
                    }
                    if (page == "hosts") {
                        if (workspace!!.hosts.isEmpty())
                            EmptyMessage("添加主机，通过 SSH 连接服务器。", Modifier.weight(1f))
                        else
                            LazyColumn(
                                Modifier.weight(1f),
                                contentPadding = PaddingValues(horizontal = 12.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                items(
                                    workspace!!.hosts.sortedByDescending { it.createdAt },
                                    key = { it.id },
                                ) { host ->
                                    Card(Modifier.fillMaxWidth()) {
                                        Column(Modifier.padding(12.dp)) {
                                            Text(
                                                host.name,
                                                style = MaterialTheme.typography.titleMedium,
                                            )
                                            Text(
                                                "${host.hostname}:${host.port}",
                                                style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                            )
                                            if (host.group.isNotBlank())
                                                Text(
                                                    host.group,
                                                    style = MaterialTheme.typography.labelSmall,
                                                )
                                            Row(
                                                Modifier.fillMaxWidth(),
                                                horizontalArrangement = Arrangement.End,
                                            ) {
                                                TextButton(
                                                    enabled = !busy,
                                                    onClick = { hostDraft = host },
                                                ) {
                                                    Text("编辑")
                                                }
                                                TextButton(
                                                    enabled = !busy,
                                                    onClick = { delete = "host" to host.id },
                                                ) {
                                                    Text("删除")
                                                }
                                                Button(
                                                    enabled = !busy,
                                                    onClick = { model.connect(host) },
                                                ) {
                                                    Text("连接")
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                    } else {
                        if (credentials.isEmpty())
                            EmptyMessage("保存密码或导入私钥，内容仅在本机加密存储。", Modifier.weight(1f))
                        else
                            LazyColumn(
                                Modifier.weight(1f),
                                contentPadding = PaddingValues(horizontal = 12.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                items(credentials, key = { it.id }) { credential ->
                                    Card(Modifier.fillMaxWidth()) {
                                        Row(
                                            Modifier.padding(12.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Column(Modifier.weight(1f)) {
                                                Text(
                                                    credential.name,
                                                    style = MaterialTheme.typography.titleMedium,
                                                )
                                                Text(
                                                    if (credential.kind == "password")
                                                        "密码 · ${credential.username}"
                                                    else "SSH 私钥",
                                                    style = MaterialTheme.typography.bodySmall,
                                                )
                                            }
                                            TextButton(
                                                enabled = !busy,
                                                onClick = { credentialDraft = credential },
                                            ) {
                                                Text("编辑")
                                            }
                                            TextButton(
                                                enabled = !busy,
                                                onClick = {
                                                    delete = "credential" to credential.id
                                                },
                                            ) {
                                                Text("删除")
                                            }
                                        }
                                    }
                                }
                            }
                    }
                }
                error?.let { message ->
                    Surface(color = MaterialTheme.colorScheme.errorContainer) {
                        Row(
                            Modifier.fillMaxWidth().padding(start = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                message,
                                Modifier.weight(1f),
                                style = MaterialTheme.typography.bodySmall,
                            )
                            TextButton(onClick = { model.error.value = null }) { Text("关闭") }
                        }
                    }
                }
            }
        }
        hostDraft?.let { draft ->
            HostEditor(draft, credentials, busy, { hostDraft = null }) {
                model.saveHost(it) { hostDraft = null }
            }
        }
        credentialDraft?.let { draft ->
            CredentialEditor(model, draft, busy, { credentialDraft = null }) { credential, secret ->
                model.saveCredential(credential, secret) { credentialDraft = null }
            }
        }
        delete?.let { target ->
            AlertDialog(
                onDismissRequest = { delete = null },
                title = { Text("确认删除") },
                text = {
                    Text(if (target.first == "credential") "删除后绑定的主机保留原引用，需要手动重新绑定。" else "删除此主机？")
                },
                confirmButton = {
                    TextButton(
                        onClick = {
                            if (target.first == "host") model.deleteHost(target.second)
                            else model.deleteCredential(target.second)
                            delete = null
                        }
                    ) {
                        Text("删除")
                    }
                },
                dismissButton = { TextButton(onClick = { delete = null }) { Text("取消") } },
            )
        }
        AuthDialog(model)
        ImportScreen(model)
    }
}

@Composable
private fun EmptyMessage(text: String, modifier: Modifier) {
    Box(modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun HostEditor(
    original: Host,
    credentials: List<Credential>,
    busy: Boolean,
    dismiss: () -> Unit,
    save: (Host) -> Unit,
) {
    var name by remember(original.id) { mutableStateOf(original.name) }
    var hostname by remember(original.id) { mutableStateOf(original.hostname) }
    var port by remember(original.id) { mutableStateOf(original.port.toString()) }
    var username by remember(original.id) { mutableStateOf(original.username) }
    var credentialId by remember(original.id) { mutableStateOf(original.credentialId) }
    var group by remember(original.id) { mutableStateOf(original.group) }
    var note by remember(original.id) { mutableStateOf(original.note) }
    var menu by remember { mutableStateOf(false) }
    var validation by remember { mutableStateOf<String?>(null) }
    val selected = credentials.find { it.id == credentialId }
    AlertDialog(
        onDismissRequest = { if (!busy) dismiss() },
        title = { Text("主机") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Field("名称", name, { name = it })
                Field("主机地址", hostname, { hostname = it })
                Field("端口", port, { port = it }, keyboard = KeyboardType.Number)
                if (selected?.kind != "password") Field("用户名", username, { username = it })
                else Text("登录账户：${selected.username}")
                if (credentialId != null)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(selected?.name ?: "缺失的凭据 · $credentialId", Modifier.weight(1f))
                        TextButton(onClick = { credentialId = null }) { Text("解绑") }
                    }
                else
                    Box {
                        OutlinedButton(
                            onClick = { menu = true },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("不绑定凭据 · 连接时认证")
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text("不绑定凭据") },
                                onClick = {
                                    credentialId = null
                                    menu = false
                                },
                            )
                            credentials.forEach { c ->
                                DropdownMenuItem(
                                    text = { Text(c.name) },
                                    onClick = {
                                        credentialId = c.id
                                        menu = false
                                    },
                                )
                            }
                        }
                    }
                Field("分组", group, { group = it })
                Field("备注", note, { note = it }, singleLine = false)
                if (original.proxyJump.isNotEmpty())
                    Text(
                        "此主机含 ProxyJump，Android 首版暂不支持，配置原样保留。",
                        style = MaterialTheme.typography.bodySmall,
                    )
                if (original.identityFile.isNotEmpty())
                    Text(
                        "原 identityFile：${original.identityFile}\n请在手机导入私钥并绑定。",
                        style = MaterialTheme.typography.bodySmall,
                    )
                validation?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    val numeric = port.toIntOrNull()
                    if (
                        name.isBlank() ||
                            hostname.isBlank() ||
                            numeric == null ||
                            numeric !in 1..65535 ||
                            (selected?.kind != "password" && username.isBlank())
                    )
                        validation = "请填写名称、地址、用户名和有效端口。"
                    else
                        save(
                            original.copy(
                                name = name,
                                hostname = hostname,
                                port = numeric,
                                username =
                                    if (selected?.kind == "password") selected.username
                                    else username,
                                credentialId = credentialId,
                                group = group,
                                note = note,
                            )
                        )
                },
            ) {
                Text(if (busy) "保存中…" else "保存")
            }
        },
        dismissButton = { TextButton(enabled = !busy, onClick = dismiss) { Text("取消") } },
    )
}

@Composable
private fun CredentialEditor(
    model: TermfaroViewModel,
    original: Credential,
    busy: Boolean,
    dismiss: () -> Unit,
    save: (Credential, String?) -> Unit,
) {
    val currentCredentials by model.credentials.collectAsState()
    val isNew = currentCredentials.none { it.id == original.id }
    var kind by remember(original.id) { mutableStateOf(original.kind) }
    var name by remember(original.id) { mutableStateOf(original.name) }
    var username by remember(original.id) { mutableStateOf(original.username) }
    var secret by remember(original.id) { mutableStateOf("") }
    var changed by remember(original.id) { mutableStateOf(false) }
    var validation by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val picker =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null)
                scope.launch {
                    try {
                        secret = model.readPrivateKey(uri)
                        changed = true
                    } catch (error: Exception) {
                        validation = error.message
                    }
                }
        }
    AlertDialog(
        onDismissRequest = { if (!busy) dismiss() },
        title = { Text("凭据") },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Field("名称", name, { name = it })
                if (isNew)
                    Row {
                        FilterChip(
                            selected = kind == "password",
                            onClick = {
                                kind = "password"
                                secret = ""
                                changed = false
                            },
                            label = { Text("密码") },
                        )
                        Spacer(Modifier.width(8.dp))
                        FilterChip(
                            selected = kind == "sshKey",
                            onClick = {
                                kind = "sshKey"
                                secret = ""
                                changed = false
                            },
                            label = { Text("私钥") },
                        )
                    }
                if (kind == "password") {
                    Field("用户名", username, { username = it })
                    Field(
                        if (isNew) "密码" else "新密码（留空保留原密码）",
                        secret,
                        {
                            secret = it
                            changed = it.isNotEmpty()
                        },
                        secret = true,
                    )
                } else {
                    Text("私钥不绑定用户名，由主机指定登录账户。", style = MaterialTheme.typography.bodySmall)
                    OutlinedButton(onClick = { picker.launch(arrayOf("*/*")) }) { Text("导入私钥文件") }
                    Field(
                        if (isNew) "私钥内容" else "替换私钥（留空保留）",
                        secret,
                        {
                            secret = it
                            changed = it.isNotEmpty()
                        },
                        secret = true,
                        singleLine = false,
                    )
                    Text("Passphrase 仅在连接时输入，不保存。", style = MaterialTheme.typography.bodySmall)
                }
                validation?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    if (
                        name.isBlank() ||
                            (kind == "password" && username.isBlank()) ||
                            (isNew && !changed)
                    )
                        validation = "请填写名称、账户及认证内容。"
                    else
                        save(
                            original.copy(
                                kind = kind,
                                name = name,
                                username = if (kind == "sshKey") original.username else username,
                                identityFile =
                                    if (kind == "sshKey" && changed) "" else original.identityFile,
                                storedPrivateKey =
                                    if (kind == "sshKey" && changed) true
                                    else original.storedPrivateKey,
                            ),
                            if (changed) secret else null,
                        )
                },
            ) {
                Text(if (busy) "保存中…" else "保存")
            }
        },
        dismissButton = { TextButton(enabled = !busy, onClick = dismiss) { Text("取消") } },
    )
}

@Composable
private fun Field(
    label: String,
    value: String,
    change: (String) -> Unit,
    secret: Boolean = false,
    singleLine: Boolean = true,
    keyboard: KeyboardType = KeyboardType.Text,
) {
    OutlinedTextField(
        value = value,
        onValueChange = change,
        label = { Text(label) },
        singleLine = singleLine,
        modifier = Modifier.fillMaxWidth(),
        visualTransformation =
            if (secret) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions =
            KeyboardOptions(keyboardType = if (secret) KeyboardType.Password else keyboard),
        maxLines = if (singleLine) 1 else 6,
    )
}

@Composable
private fun AuthDialog(model: TermfaroViewModel) {
    val broker by model.auth.collectAsState()
    val request by broker.pending.collectAsState()
    request?.let { current ->
        key(current.id) {
            val values = remember {
                mutableStateListOf<String>().also { list ->
                    current.fields.forEach { list.add("") }
                }
            }
            AlertDialog(
                onDismissRequest = { broker.answer(current.id, AuthResponse(false)) },
                title = { Text(current.title) },
                text = {
                    Column(
                        Modifier.verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        SelectionContainer {
                            Text(current.message, style = MaterialTheme.typography.bodySmall)
                        }
                        current.fields.forEachIndexed { index, field ->
                            Field(
                                field.label,
                                values[index],
                                { values[index] = it },
                                secret = !field.echo,
                            )
                        }
                    }
                },
                confirmButton = {
                    TextButton(
                        onClick = { broker.answer(current.id, AuthResponse(true, values.toList())) }
                    ) {
                        Text(if (current.trust) "已核对，信任" else "继续")
                    }
                },
                dismissButton = {
                    TextButton(onClick = { broker.answer(current.id, AuthResponse(false)) }) {
                        Text("取消")
                    }
                },
            )
        }
    }
}

@Composable
private fun SessionScreen(model: TermfaroViewModel, host: Host, modifier: Modifier) {
    val status by model.status.collectAsState()
    val connected by model.connected.collectAsState()
    var files by remember { mutableStateOf(false) }
    var paste by remember { mutableStateOf(false) }
    var text by remember { mutableStateOf("") }
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(host.name, style = MaterialTheme.typography.titleSmall)
                Text(status, style = MaterialTheme.typography.labelSmall)
            }
            TextButton(
                enabled = connected,
                onClick = {
                    files = !files
                    if (files)
                        model.list(
                            if (model.remotePath.value.isBlank()) "." else model.remotePath.value
                        )
                },
            ) {
                Text(if (files) "终端" else "文件")
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            TerminalWebView(model, Modifier.fillMaxSize(), visible = !files)
            if (files) Surface(Modifier.fillMaxSize()) { FileScreen(model) }
        }
        if (!files)
            Row(
                Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                listOf(
                        "Esc" to "\u001b",
                        "Tab" to "\t",
                        "Ctrl-C" to "\u0003",
                        "↑" to "\u001b[A",
                        "↓" to "\u001b[B",
                        "←" to "\u001b[D",
                        "→" to "\u001b[C",
                    )
                    .forEach { (title, value) ->
                        TextButton(
                            enabled = connected,
                            onClick = { model.input(value.toByteArray()) },
                            contentPadding = PaddingValues(horizontal = 10.dp),
                        ) {
                            Text(title, fontFamily = FontFamily.Monospace)
                        }
                    }
                TextButton(enabled = connected, onClick = { paste = true }) { Text("粘贴") }
            }
    }
    if (paste)
        AlertDialog(
            onDismissRequest = {
                paste = false
                text = ""
            },
            title = { Text("粘贴到终端") },
            text = { Field("文本（发送后可能被远程执行）", text, { text = it }, singleLine = false) },
            confirmButton = {
                TextButton(
                    onClick = {
                        model.input(text.toByteArray())
                        text = ""
                        paste = false
                    }
                ) {
                    Text("发送")
                }
            },
            dismissButton = {
                TextButton(
                    onClick = {
                        text = ""
                        paste = false
                    }
                ) {
                    Text("取消")
                }
            },
        )
}

@Composable
private fun KnownHostsScreen(model: TermfaroViewModel, modifier: Modifier) {
    val keys by model.trustedKeys.collectAsState()
    val busy by model.busy.collectAsState()
    var selected by remember { mutableStateOf<TrustedKey?>(null) }
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("已知主机", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
            TextButton(enabled = !busy, onClick = { model.loadTrust() }) { Text("刷新") }
        }
        if (keys?.isEmpty() == true) EmptyMessage("尚无已信任的主机密钥。", Modifier.weight(1f))
        else
            LazyColumn(
                Modifier.weight(1f),
                contentPadding = PaddingValues(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(keys ?: emptyList(), key = { it.host + ":" + it.key }) { record ->
                    Card(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp)) {
                            Text(record.host, style = MaterialTheme.typography.titleSmall)
                            SelectionContainer {
                                Text(
                                    "${record.type}\n${fingerprint(record.key)}",
                                    style = MaterialTheme.typography.bodySmall,
                                    fontFamily = FontFamily.Monospace,
                                )
                            }
                            TextButton(
                                enabled = !busy,
                                onClick = { selected = record },
                                modifier = Modifier.align(Alignment.End),
                            ) {
                                Text("删除信任")
                            }
                        }
                    }
                }
            }
    }
    selected?.let { record ->
        AlertDialog(
            onDismissRequest = { selected = null },
            title = { Text("删除主机信任？") },
            text = { Text("${record.host}\n请先通过可信渠道核验新的主机指纹。下一次连接会重新要求确认。") },
            confirmButton = {
                TextButton(
                    onClick = {
                        model.deleteTrustedKey(record)
                        selected = null
                    }
                ) {
                    Text("删除")
                }
            },
            dismissButton = { TextButton(onClick = { selected = null }) { Text("取消") } },
        )
    }
}

private fun fingerprint(encoded: String): String =
    "SHA256:" +
        Base64.getEncoder()
            .withoutPadding()
            .encodeToString(
                MessageDigest.getInstance("SHA-256").digest(Base64.getDecoder().decode(encoded))
            )

@Composable
private fun FileScreen(model: TermfaroViewModel) {
    val path by model.remotePath.collectAsState()
    val entries by model.remoteFiles.collectAsState()
    val busy by model.transferBusy.collectAsState()
    val ready by model.downloadReady.collectAsState()
    var upload by remember { mutableStateOf<Pair<Uri, String>?>(null) }
    var name by remember { mutableStateOf("") }
    var overwrite by remember { mutableStateOf(false) }
    val picker =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null)
                try {
                    val filename = model.documentName(uri)
                    upload = uri to filename
                    name = filename
                    overwrite = false
                } catch (error: Exception) {
                    model.error.value = error.message
                }
        }
    val save =
        rememberLauncherForActivityResult(
            ActivityResultContracts.CreateDocument("application/octet-stream")
        ) {
            model.saveDownload(it)
        }
    LaunchedEffect(ready) { ready?.let { save.launch(it.second) } }
    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(
                enabled = !busy && path.isNotEmpty(),
                onClick = { model.list(path.trimEnd('/') + "/..") },
            ) {
                Text("↑")
            }
            Text(
                path,
                Modifier.weight(1f),
                maxLines = 2,
                style = MaterialTheme.typography.bodySmall,
            )
            TextButton(enabled = !busy && path.isNotEmpty(), onClick = { model.list(path) }) {
                Text("刷新")
            }
            TextButton(
                enabled = !busy && path.isNotEmpty(),
                onClick = { picker.launch(arrayOf("*/*")) },
            ) {
                Text("上传")
            }
        }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        LazyColumn(Modifier.weight(1f)) {
            items(entries, key = { it.name }) { file ->
                ListItem(
                    headlineContent = { Text(file.name) },
                    supportingContent = {
                        Text(
                            if (file.directory) "文件夹" else "${file.size} B",
                            style = MaterialTheme.typography.bodySmall,
                        )
                    },
                    leadingContent = { Text(if (file.directory) "▣" else "▤") },
                    trailingContent = {
                        TextButton(
                            enabled = !busy,
                            onClick = {
                                if (file.directory) model.list(path.trimEnd('/') + "/" + file.name)
                                else model.prepareDownload(file)
                            },
                        ) {
                            Text(if (file.directory) "打开" else "下载")
                        }
                    },
                )
                HorizontalDivider()
            }
        }
    }
    upload?.let { pending ->
        AlertDialog(
            onDismissRequest = { upload = null },
            title = { Text("上传文件") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Field("远程文件名", name, { name = it })
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = overwrite, onCheckedChange = { overwrite = it })
                        Text("允许覆盖同名文件")
                    }
                }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        model.upload(pending.first, name, overwrite)
                        upload = null
                    }
                ) {
                    Text("上传")
                }
            },
            dismissButton = { TextButton(onClick = { upload = null }) { Text("取消") } },
        )
    }
}
