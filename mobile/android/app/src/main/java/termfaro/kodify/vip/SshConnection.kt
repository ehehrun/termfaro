package termfaro.kodify.vip

import com.jcraft.jsch.*
import java.io.InputStream
import java.io.OutputStream
import java.security.MessageDigest
import java.util.Base64
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow

data class AuthField(val label: String, val echo: Boolean)

data class AuthRequest(
    val title: String,
    val message: String,
    val fields: List<AuthField>,
    val trust: Boolean = false,
    val id: String = UUID.randomUUID().toString(),
)

data class AuthResponse(val accepted: Boolean, val values: List<String> = emptyList())

class AuthBroker {
    val pending = MutableStateFlow<AuthRequest?>(null)
    private var response: CompletableFuture<AuthResponse>? = null
    private var cancelled = false

    @Synchronized
    fun answer(expectedId: String, answer: AuthResponse) {
        if (pending.value?.id == expectedId) response?.complete(answer)
    }

    fun ask(request: AuthRequest): AuthResponse {
        val wait = CompletableFuture<AuthResponse>()
        synchronized(this) {
            if (cancelled) return AuthResponse(false)
            check(response == null)
            response = wait
            pending.value = request
        }
        return try {
            wait.get(180, TimeUnit.SECONDS)
        } finally {
            synchronized(this) {
                response = null
                pending.value = null
            }
        }
    }

    @Synchronized
    fun cancel() {
        cancelled = true
        response?.complete(AuthResponse(false))
    }
}

/**
 * Authentication/trust stay native; the terminal receives only post-authentication channel bytes.
 */
class SshConnection(
    private val store: EncryptedStore,
    private val broker: AuthBroker,
    private val notice: (String) -> Unit,
) {
    val output = Channel<ByteArray>(8)
    @Volatile private var session: Session? = null
    @Volatile private var shell: ChannelShell? = null
    private val clients = mutableSetOf<ChannelSftp>()
    private val jsch = JSch()
    private var stdin: OutputStream? = null
    private var stdout: InputStream? = null
    private val writeLock = Any()
    @Volatile private var closed = false
    @Volatile private var columns = 80
    @Volatile private var rows = 24

    fun connect(host: Host) {
        require(host.proxyJump.isBlank()) { "Android 首版暂不支持 ProxyJump；此配置未连接。" }
        require(host.hostname.isNotBlank() && host.port in 1..65535) { "主机地址或端口无效" }
        val credential =
            host.credentialId?.let { id ->
                checkNotNull(store.credentials().credentials.singleOrNull { it.id == id }) {
                    "绑定凭据不存在，请编辑主机。"
                }
            }
        val account = if (credential?.kind == "password") credential.username else host.username
        require(account.isNotBlank()) { "请输入登录用户名" }
        val username =
            host.jumpserver?.let { route ->
                require(
                    listOf(account, route.username, route.asset).all {
                        it.isNotBlank() && '@' !in it
                    }
                ) {
                    "JumpServer 登录组件无效"
                }
                "$account@${route.username}@${route.asset}"
            } ?: account
        if (credential?.kind == "sshKey") {
            require(credential.storedPrivateKey == true) {
                "请在凭据库导入私钥；桌面 identityFile 路径不能在 Android 使用。"
            }
            val key =
                checkNotNull(store.credentials().private_keys[credential.id]) { "已保存的私钥不可用" }
                    .toByteArray(Charsets.UTF_8)
            try {
                jsch.addIdentity(credential.id, key, null, null)
            } finally {
                key.fill(0)
            }
        } else if (credential == null && host.identityFile.isNotEmpty()) {
            error("请先将私钥导入 Android 凭据库；不会读取桌面 identityFile 路径。")
        }
        check(!closed) { "连接已取消" }
        jsch.hostKeyRepository =
            object : HostKeyRepository {
                override fun check(hostname: String, key: ByteArray): Int {
                    val trusted = store.trust()
                    val existing = trusted.keys.filter { it.host == hostname }
                    val encoded = Base64.getEncoder().encodeToString(key)
                    if (existing.any { it.key == encoded }) return HostKeyRepository.OK
                    check(existing.isEmpty()) { "主机密钥已变化，拒绝连接：$hostname。请通过可信渠道核验服务器。" }
                    val parsed = HostKey(hostname, key)
                    val fingerprint =
                        "SHA256:" +
                            Base64.getEncoder()
                                .withoutPadding()
                                .encodeToString(MessageDigest.getInstance("SHA-256").digest(key))
                    val accepted =
                        broker
                            .ask(
                                AuthRequest(
                                    "确认主机密钥",
                                    "$hostname\n${parsed.type}\n$fingerprint\n\n请先通过可信渠道核对指纹。",
                                    emptyList(),
                                    true,
                                )
                            )
                            .accepted
                    check(accepted) { "未信任此主机密钥" }
                    check(!closed) { "连接已取消" }
                    val current = store.trust()
                    check(current.keys.none { it.host == hostname && it.key != encoded }) {
                        "主机信任记录已更改"
                    }
                    store.saveTrust(
                        current.copy(
                            keys =
                                current.keys.filterNot { it.host == hostname } +
                                    TrustedKey(hostname, parsed.type, encoded)
                        )
                    )
                    return HostKeyRepository.OK
                }

                override fun add(hostkey: HostKey, ui: UserInfo?) {
                    error("主机信任只能通过明确确认写入")
                }

                override fun remove(host: String, type: String?) {
                    error("连接不能删除主机密钥")
                }

                override fun remove(host: String, type: String?, key: ByteArray?) {
                    error("连接不能删除主机密钥")
                }

                override fun getKnownHostsRepositoryID() = "Termfaro encrypted Android host trust"

                override fun getHostKey(): Array<HostKey> =
                    store
                        .trust()
                        .keys
                        .map { HostKey(it.host, Base64.getDecoder().decode(it.key)) }
                        .toTypedArray()

                override fun getHostKey(host: String?, type: String?): Array<HostKey> =
                    getHostKey()
                        .filter {
                            (host == null || it.host == host) && (type == null || it.type == type)
                        }
                        .toTypedArray()
            }
        var automaticAttempted = false
        var password: String? = null
        var passphrase: String? = null
        fun automaticPassword(): String? {
            if (automaticAttempted || credential?.kind != "password") return null
            automaticAttempted = true
            return store.automaticPassword(credential.id, account)
        }
        val userInfo =
            object : UserInfo, UIKeyboardInteractive {
                override fun getPassword(): String? = password.also { password = null }

                override fun getPassphrase(): String? = passphrase.also { passphrase = null }

                override fun promptPassword(message: String): Boolean {
                    password = automaticPassword()
                    if (password != null) return true
                    val answer =
                        broker.ask(
                            AuthRequest(
                                "SSH 密码",
                                "$username@${host.hostname}:${host.port}",
                                listOf(AuthField("登录密码", false)),
                            )
                        )
                    password = answer.values.firstOrNull()
                    return answer.accepted
                }

                override fun promptPassphrase(message: String): Boolean {
                    val answer =
                        broker.ask(
                            AuthRequest("私钥口令", message, listOf(AuthField("Passphrase", false)))
                        )
                    passphrase = answer.values.firstOrNull()
                    return answer.accepted
                }

                override fun promptYesNo(message: String): Boolean = false

                override fun showMessage(message: String) {
                    notice(message)
                }

                override fun promptKeyboardInteractive(
                    destination: String,
                    name: String,
                    instruction: String,
                    prompts: Array<out String>,
                    echo: BooleanArray,
                ): Array<String>? {
                    val responses = arrayOfNulls<String>(prompts.size)
                    val passwordIndex =
                        prompts.indices.firstOrNull { index ->
                            !echo[index] &&
                                prompts[index].trim().lowercase() in
                                    setOf(
                                        "password:",
                                        "password",
                                        "$username@${host.hostname}'s password:".lowercase(),
                                    )
                        }
                    if (passwordIndex != null)
                        automaticPassword()?.let { responses[passwordIndex] = it }
                    val pending = prompts.indices.filter { responses[it] == null }
                    if (pending.isNotEmpty() || prompts.isEmpty()) {
                        val answer =
                            broker.ask(
                                AuthRequest(
                                    name.ifBlank { "SSH 交互认证" },
                                    "$destination\n$instruction",
                                    pending.map { AuthField(prompts[it], echo[it]) },
                                )
                            )
                        if (!answer.accepted) return null
                        check(answer.values.size == pending.size) { "认证响应数量不匹配" }
                        pending.forEachIndexed { index, promptIndex ->
                            responses[promptIndex] = answer.values[index]
                        }
                    }
                    return Array(prompts.size) { checkNotNull(responses[it]) }
                }
            }
        val connection = jsch.getSession(username, host.hostname, host.port)
        session = connection
        connection.setConfig("StrictHostKeyChecking", "yes")
        connection.setConfig("PreferredAuthentications", "publickey,keyboard-interactive,password")
        connection.userInfo = userInfo
        connection.setServerAliveInterval(30_000)
        connection.setServerAliveCountMax(3)
        connection.connect(30_000)
        check(!closed) { "连接已取消" }
        val channel = connection.openChannel("shell") as ChannelShell
        shell = channel
        channel.setAgentForwarding(false)
        channel.setPtyType("xterm-256color", columns, rows, 0, 0)
        stdin = channel.outputStream
        stdout = channel.inputStream
        channel.connect(30_000)
        resize(columns, rows)
    }

    suspend fun readTerminal() {
        val input = checkNotNull(stdout)
        val buffer = ByteArray(8192)
        while (!closed) {
            val count = input.read(buffer)
            if (count < 0) break
            output.send(buffer.copyOf(count))
        }
    }

    fun write(bytes: ByteArray) {
        synchronized(writeLock) {
            checkNotNull(stdin) { "终端尚未连接" }
                .apply {
                    write(bytes)
                    flush()
                }
        }
    }

    fun resize(cols: Int, lines: Int) {
        if (cols > 0 && lines > 0) {
            columns = cols
            rows = lines
            val channel = shell
            if (channel != null && channel.isConnected)
                TermfaroWindowChange.resize(channel, cols, lines)
        }
    }

    private fun <T> sftp(action: (ChannelSftp) -> T): T {
        val channel = checkNotNull(session) { "尚未连接" }.openChannel("sftp") as ChannelSftp
        synchronized(clients) {
            check(!closed)
            clients.add(channel)
        }
        return try {
            channel.connect(30_000)
            action(channel)
        } finally {
            synchronized(clients) { clients.remove(channel) }
            channel.disconnect()
        }
    }

    fun list(path: String): Pair<String, List<RemoteFile>> = sftp { channel ->
        val resolved = channel.realpath(path)
        resolved to
            channel
                .ls(literal(resolved))
                .map { it as ChannelSftp.LsEntry }
                .filter { it.filename != "." && it.filename != ".." }
                .map {
                    RemoteFile(
                        it.filename,
                        it.attrs.size,
                        it.attrs.isDir,
                        it.attrs.mTime.toLong() * 1000,
                    )
                }
                .sortedWith(compareByDescending<RemoteFile> { it.directory }.thenBy { it.name })
    }

    private fun literal(path: String): String = buildString {
        path.forEach {
            if (it == '\\' || it == '?' || it == '*') append('\\')
            append(it)
        }
    }

    fun download(path: String, output: OutputStream) = sftp { it.get(literal(path), output) }

    fun upload(directory: String, name: String, input: InputStream, overwrite: Boolean) =
        sftp { channel ->
            require(
                name.isNotBlank() && name !in setOf(".", "..") && '/' !in name && '\u0000' !in name
            ) {
                "文件名无效"
            }
            val target = directory.trimEnd('/') + "/" + name
            val exists =
                try {
                    channel.lstat(literal(target))
                    true
                } catch (error: SftpException) {
                    if (error.id != ChannelSftp.SSH_FX_NO_SUCH_FILE) throw error
                    false
                }
            if (exists) {
                check(overwrite) { "远程文件已存在，请明确选择覆盖。" }
                check(channel.getExtension("posix-rename@openssh.com") == "1") {
                    "服务器不支持原子覆盖；请使用其他文件名。"
                }
            }
            val posixRename = channel.getExtension("posix-rename@openssh.com") == "1"
            if (!overwrite && posixRename)
                check(channel.getExtension("hardlink@openssh.com") == "1") {
                    "服务器不支持原子创建新文件；为防止覆盖竞争文件，此上传未开始。"
                }
            val temporary = directory.trimEnd('/') + "/.termfaro-upload-" + UUID.randomUUID()
            try {
                channel.put(input, literal(temporary))
                if (!overwrite && posixRename) {
                    channel.hardlink(literal(temporary), literal(target))
                    channel.rm(literal(temporary))
                } else channel.rename(literal(temporary), literal(target))
            } catch (error: Exception) {
                try {
                    channel.rm(literal(temporary))
                } catch (cleanup: Exception) {
                    error.addSuppressed(cleanup)
                }
                throw error
            }
        }

    @Synchronized
    fun close() {
        if (closed) return
        closed = true
        broker.cancel()
        synchronized(clients) {
            clients.forEach { it.disconnect() }
            clients.clear()
        }
        shell?.disconnect()
        session?.disconnect()
        output.close()
        jsch.removeAllIdentity()
    }
}
