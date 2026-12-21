package termfaro.kodify.vip

import android.app.Application
import android.net.Uri
import android.provider.OpenableColumns
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.File
import java.io.IOException
import java.util.UUID
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

class TermfaroViewModel(application: Application) : AndroidViewModel(application) {
    private val store =
        EncryptedStore(application.filesDir, File(application.noBackupFilesDir, "security"))
    private val _workspace = MutableStateFlow<Workspace?>(null)
    val workspace = _workspace.asStateFlow()
    val credentials = MutableStateFlow<List<Credential>>(emptyList())
    val trustedKeys = MutableStateFlow<List<TrustedKey>?>(null)
    val error = MutableStateFlow<String?>(null)
    val busy = MutableStateFlow(false)
    val status = MutableStateFlow("未连接")
    val activeHost = MutableStateFlow<Host?>(null)
    val connected = MutableStateFlow(false)
    val remotePath = MutableStateFlow("")
    val remoteFiles = MutableStateFlow<List<RemoteFile>>(emptyList())
    val auth = MutableStateFlow(AuthBroker())
    val sessionToken = MutableStateFlow<String?>(null)
    val transferBusy = MutableStateFlow(false)
    val downloadReady = MutableStateFlow<Pair<File, String>?>(null)
    val importState = MutableStateFlow<ImportState?>(null)
    @Volatile private var transferSession: TransferSession? = null
    private var importJob: Job? = null
    private val stateChanges = Mutex()
    private var connection: SshConnection? = null
    private var connectionJob: Job? = null
    private val cleanupJob = SupervisorJob()
    private val cleanupScope = CoroutineScope(cleanupJob + Dispatchers.IO)
    private val terminalInput = Channel<Pair<SshConnection, ByteArray>>(32)

    init {
        work {
            _workspace.value = store.workspace()
            credentials.value = store.credentials().credentials
            store.recoveryWarning?.let { error.value = it }
        }
        viewModelScope.launch(Dispatchers.IO) {
            for ((transport, bytes) in terminalInput) {
                try {
                    if (connection === transport) transport.write(bytes)
                } catch (failure: Exception) {
                    if (connection === transport) error.value = failure.message
                }
            }
        }
    }

    private fun work(action: suspend () -> Unit) {
        if (busy.value) return
        busy.value = true
        viewModelScope.launch(Dispatchers.IO) {
            try {
                stateChanges.withLock { action() }
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                error.value = failure.message ?: failure.javaClass.simpleName
            } finally {
                busy.value = false
            }
        }
    }

    fun saveHost(host: Host, onSaved: () -> Unit) = work {
        require(host.name.isNotBlank() && host.hostname.isNotBlank() && host.port in 1..65535) {
            "请输入名称、地址和有效端口"
        }
        require(
            host.username.isNotBlank() ||
                credentials.value.any { it.id == host.credentialId && it.kind == "password" }
        ) {
            "请输入登录用户名"
        }
        val updated = store.updateWorkspace { current ->
            val original = current.hosts.find { it.id == host.id }
            val saved =
                host.copy(
                    createdAt =
                        if (original != null) original.createdAt
                        else host.createdAt ?: System.currentTimeMillis(),
                    lastUsedAt = original?.lastUsedAt,
                )
            current.copy(
                hosts =
                    if (original == null) current.hosts + saved
                    else current.hosts.map { if (it.id == host.id) saved else it }
            )
        }
        _workspace.value = updated
        withContext(Dispatchers.Main) { onSaved() }
    }

    fun deleteHost(id: String) = work {
        val updated = store.updateWorkspace {
            it.copy(hosts = it.hosts.filterNot { host -> host.id == id })
        }
        _workspace.value = updated
    }

    fun saveCredential(credential: Credential, secret: String?, onSaved: () -> Unit) = work {
        require(credential.name.isNotBlank()) { "请输入凭据名称" }
        require(credential.kind in setOf("password", "sshKey")) { "凭据类型无效" }
        if (credential.kind == "password") require(credential.username.isNotBlank()) { "请输入凭据用户名" }
        val updated = store.updateCredentials { current ->
            val original = current.credentials.find { it.id == credential.id }
            require(secret != null || original != null) { "请输入密码或导入私钥" }
            if (credential.kind == "sshKey" && secret != null) {
                require(secret.toByteArray().size <= 65536 && secret.isNotBlank()) {
                    "私钥为空或超过64 KiB"
                }
                val bytes = secret.toByteArray()
                try {
                    com.jcraft.jsch.JSch().apply {
                        addIdentity(credential.id, bytes, null, null)
                        removeAllIdentity()
                    }
                } finally {
                    bytes.fill(0)
                }
            }
            current.copy(
                credentials =
                    if (original == null) current.credentials + credential
                    else current.credentials.map { if (it.id == credential.id) credential else it },
                passwords =
                    if (secret != null && credential.kind == "password")
                        current.passwords + (credential.id to secret)
                    else current.passwords,
                private_keys =
                    if (secret != null && credential.kind == "sshKey")
                        current.private_keys + (credential.id to secret)
                    else current.private_keys,
            )
        }
        credentials.value = updated.credentials
        withContext(Dispatchers.Main) { onSaved() }
    }

    fun deleteCredential(id: String) = work {
        val updated = store.updateCredentials { current ->
            current.copy(
                credentials = current.credentials.filterNot { it.id == id },
                passwords = current.passwords - id,
                private_keys = current.private_keys - id,
            )
        }
        credentials.value = updated.credentials
    }

    fun loadTrust() = work { trustedKeys.value = store.trust().keys }

    fun deleteTrustedKey(key: TrustedKey) = work {
        val current = store.trust()
        check(key in current.keys) { "主机信任记录已变化，请刷新后重试。" }
        val updated = current.copy(keys = current.keys - key)
        store.saveTrust(updated)
        trustedKeys.value = updated.keys
    }

    fun connect(host: Host) {
        if (connectionJob != null || connection != null) return
        val broker = AuthBroker()
        auth.value = broker
        val transport = SshConnection(store, broker) { if (auth.value === broker) error.value = it }
        connection = transport
        sessionToken.value = UUID.randomUUID().toString()
        activeHost.value = host
        status.value = "正在连接…"
        connectionJob =
            viewModelScope.launch(Dispatchers.IO) {
                try {
                    transport.connect(host)
                    if (connection !== transport) return@launch
                    connected.value = true
                    status.value = "已连接"
                    try {
                        stateChanges.withLock {
                            val updated = store.updateWorkspace { current ->
                                current.copy(
                                    hosts =
                                        current.hosts.map {
                                            if (it.id == host.id)
                                                it.copy(lastUsedAt = System.currentTimeMillis())
                                            else it
                                        }
                                )
                            }
                            _workspace.value = updated
                        }
                    } catch (failure: Exception) {
                        error.value = "连接已建立，但使用时间未保存：${failure.message}"
                    }
                    transport.readTerminal()
                    if (connection === transport) status.value = "连接已结束"
                } catch (failure: Exception) {
                    if (failure !is CancellationException && connection === transport) {
                        error.value = failure.message ?: failure.javaClass.simpleName
                        status.value = "连接失败"
                    }
                } finally {
                    if (connection === transport) connected.value = false
                    transport.close()
                }
            }
    }

    fun disconnect() {
        val previous = connection
        connection = null
        auth.value.cancel()
        connectionJob?.cancel()
        connectionJob = null
        activeHost.value = null
        connected.value = false
        status.value = "未连接"
        remoteFiles.value = emptyList()
        remotePath.value = ""
        downloadReady.value?.let { if (!it.first.delete()) error.value = "下载临时文件清理失败" }
        downloadReady.value = null
        if (previous != null) cleanupScope.launch { previous.close() }
    }

    fun openImport() {
        if (importState.value == null && workspace.value != null)
            importState.value = ImportState.Scanning()
    }

    fun scannerFailed(message: String, expectedScanId: String) {
        if ((importState.value as? ImportState.Scanning)?.id == expectedScanId)
            importState.value = ImportState.Failed(message)
    }

    fun scannedTransfer(text: String, expectedScanId: String) {
        if ((importState.value as? ImportState.Scanning)?.id != expectedScanId) return
        try {
            val session = TransferSession(TransferOffer.parse(text))
            transferSession = session
            importState.value = ImportState.Connecting
            importJob =
                viewModelScope.launch(Dispatchers.IO) {
                    try {
                        val code = session.connect()
                        if (transferSession !== session) return@launch
                        importState.value = ImportState.Waiting(code)
                        val payload = session.receive()
                        val preview = store.previewImport(payload)
                        if (transferSession === session)
                            importState.value = ImportState.Review(code, preview)
                    } catch (failure: Exception) {
                        if (transferSession === session) {
                            transferSession = null
                            importState.value =
                                ImportState.Failed(failure.message ?: failure.javaClass.simpleName)
                        }
                        session.close()
                    }
                }
        } catch (failure: Exception) {
            importState.value = ImportState.Failed(failure.message ?: failure.javaClass.simpleName)
        }
    }

    fun confirmImport(codeConfirmed: Boolean, localReferencesConfirmed: Boolean) {
        val review = importState.value as? ImportState.Review ?: return
        val session = transferSession ?: return
        val preview = review.preview
        if (
            !codeConfirmed ||
                (preview.localCredentials.isNotEmpty() && !localReferencesConfirmed)
        )
            return
        importState.value = ImportState.Committing
        importJob = cleanupScope.launch {
            try {
                val committed = stateChanges.withLock {
                    store.commitImport(preview, localReferencesConfirmed).also { result ->
                        withContext(Dispatchers.Main) {
                            _workspace.value = result.workspace
                            credentials.value = result.credentials.credentials
                        }
                    }
                }
                val receiptWarning =
                    try {
                        session.receipt("imported")
                        null
                    } catch (failure: Exception) {
                        "本机导入已完成，但确认回执发送失败：${failure.message}"
                    }
                importState.value =
                    ImportState.Done(
                        summary =
                            "已新增 ${preview.newHosts} 个主机、${preview.newCredentials} 项凭据。" +
                                "跳过本机已有的 ${preview.skippedHosts} 个主机、${preview.skippedCredentials} 项凭据。",
                        warning = listOfNotNull(committed.warning, receiptWarning).joinToString("\n"),
                    )
            } catch (failure: Exception) {
                importState.value =
                    ImportState.Failed(failure.message ?: failure.javaClass.simpleName)
            } finally {
                session.close()
                if (transferSession === session) transferSession = null
            }
        }
    }

    fun cancelImport() {
        if (importState.value == ImportState.Committing) return
        val previous = transferSession
        transferSession = null
        importJob?.cancel()
        importJob = null
        importState.value = null
        if (previous != null) cleanupScope.launch { previous.close() }
    }

    fun output(): Channel<ByteArray>? = connection?.output

    fun input(data: ByteArray, expectedSession: String? = sessionToken.value) {
        if (expectedSession != sessionToken.value) return
        val transport = connection ?: return
        if (!terminalInput.trySend(transport to data).isSuccess) error.value = "终端输入队列已满，请稍后重试。"
    }

    fun resize(cols: Int, rows: Int, expectedSession: String? = sessionToken.value) {
        if (expectedSession != sessionToken.value) return
        val transport = connection ?: return
        viewModelScope.launch(Dispatchers.IO) {
            try {
                transport.resize(cols, rows)
            } catch (failure: Exception) {
                if (connection === transport) error.value = failure.message
            }
        }
    }

    fun list(path: String = ".") {
        val transport = connection ?: return
        transfer {
            val result = transport.list(path)
            if (connection === transport) {
                remotePath.value = result.first
                remoteFiles.value = result.second
            }
        }
    }

    private fun transfer(action: suspend () -> Unit) {
        if (transferBusy.value) return
        transferBusy.value = true
        viewModelScope.launch(Dispatchers.IO) {
            try {
                action()
            } catch (failure: Exception) {
                if (failure is CancellationException) throw failure
                error.value = failure.message ?: failure.javaClass.simpleName
            } finally {
                transferBusy.value = false
            }
        }
    }

    fun upload(uri: Uri, name: String, overwrite: Boolean) {
        val transport = connection ?: return
        val path = remotePath.value
        transfer {
            val resolver = getApplication<Application>().contentResolver
            checkNotNull(resolver.openInputStream(uri)) { "无法读取所选文档" }
                .use { transport.upload(path, name, it, overwrite) }
            val result = transport.list(path)
            if (connection === transport) {
                remotePath.value = result.first
                remoteFiles.value = result.second
            }
        }
    }

    fun prepareDownload(file: RemoteFile) {
        val transport = connection ?: return
        val path = remotePath.value
        transfer {
            require(!file.directory)
            val temporary =
                File.createTempFile("download-", ".part", getApplication<Application>().cacheDir)
            try {
                temporary.outputStream().use {
                    transport.download(path.trimEnd('/') + "/" + file.name, it)
                }
                if (connection !== transport) {
                    temporary.delete()
                    return@transfer
                }
                downloadReady.value?.first?.delete()
                downloadReady.value = temporary to file.name
            } catch (failure: Exception) {
                temporary.delete()
                throw failure
            }
        }
    }

    fun saveDownload(uri: Uri?) {
        val prepared = downloadReady.value ?: return
        if (uri == null) {
            downloadReady.value = null
            if (!prepared.first.delete()) error.value = "下载临时文件清理失败"
            return
        }
        viewModelScope.launch {
            transferBusy.first { !it }
            if (downloadReady.value !== prepared) return@launch
            downloadReady.value = null
            transfer {
                try {
                    checkNotNull(
                            getApplication<Application>()
                                .contentResolver
                                .openOutputStream(uri, "wt")
                        ) {
                            "无法写入所选文档"
                        }
                        .use { output -> prepared.first.inputStream().use { it.copyTo(output) } }
                } finally {
                    check(prepared.first.delete()) { "下载临时文件清理失败" }
                }
            }
        }
    }

    fun documentName(uri: Uri): String {
        val resolver = getApplication<Application>().contentResolver
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor
            ->
            if (cursor.moveToFirst()) return cursor.getString(0)
        }
        throw IOException("所选文档未提供文件名")
    }

    suspend fun readPrivateKey(uri: Uri): String =
        withContext(Dispatchers.IO) {
            checkNotNull(getApplication<Application>().contentResolver.openInputStream(uri)) {
                    "无法读取私钥文档"
                }
                .use { stream ->
                    val bytes = ByteArray(65537)
                    var size = 0
                    while (size < bytes.size) {
                        val count = stream.read(bytes, size, bytes.size - size)
                        if (count < 0) break
                        size += count
                    }
                    require(size <= 65536) { "私钥超过64 KiB" }
                    String(bytes, 0, size, Charsets.UTF_8)
                }
        }

    override fun onCleared() {
        cancelImport()
        disconnect()
        cleanupJob.complete()
        terminalInput.close()
    }
}
