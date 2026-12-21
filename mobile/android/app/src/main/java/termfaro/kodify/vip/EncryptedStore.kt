package termfaro.kodify.vip

import java.io.File
import java.io.FileOutputStream
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.nio.file.attribute.PosixFilePermissions
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

@Serializable
private data class ImportJournal(
    val workspaceBefore: String,
    val credentialsBefore: String,
    val workspaceAfter: String,
    val credentialsAfter: String,
)

data class ImportCommitted(
    val workspace: Workspace,
    val credentials: CredentialStore,
    val warning: String?,
)

/** The device key is deliberately outside business files and Android backup. */
class EncryptedStore(private val directory: File, private val securityDirectory: File) {
    private companion object {
        val storageLock = Any()
    }

    private val json = Json {
        encodeDefaults = true
        explicitNulls = false
    }
    private val workspaceFile = File(directory, "76491e50-78c3-477b-a066-36f9bbb6e13f.tto")
    private val credentialFile = File(directory, "a42245c3-cebd-4bbb-8d1a-c02950ccd48e.tto")
    private val trustFile = File(directory, "65cd0406-15d1-42f5-b192-cd871ef7eae8.tto")
    private val journalFile = File(directory, "a2e0c243-5263-4dc5-ae7f-f165cab16dfb.tto")
    private val workspaceStage = File(directory, "${workspaceFile.name}.import")
    private val credentialStage = File(directory, "${credentialFile.name}.import")
    private val random = SecureRandom()
    var recoveryWarning: String? = null
        private set

    private fun key(): ByteArray {
        val file = File(securityDirectory, "device.key")
        if (!file.exists()) {
            val payloads =
                listOf(
                    workspaceFile,
                    credentialFile,
                    trustFile,
                    journalFile,
                    workspaceStage,
                    credentialStage,
                )
            check(payloads.none { it.exists() || File(directory, "${it.name}.new").exists() }) {
                "设备密钥缺失；保留现有加密文件，请恢复原设备密钥。"
            }
            check(securityDirectory.isDirectory || securityDirectory.mkdirs()) { "无法创建安全目录" }
            val bytes = ByteArray(32).also(random::nextBytes)
            FileChannel.open(
                    file.toPath(),
                    setOf(StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE),
                    PosixFilePermissions.asFileAttribute(
                        PosixFilePermissions.fromString("rw-------")
                    ),
                )
                .use { channel ->
                    val buffer = ByteBuffer.wrap(bytes)
                    while (buffer.hasRemaining()) channel.write(buffer)
                    channel.force(true)
                }
        }
        check(file.length() == 32L) { "设备密钥损坏；未替换密钥或加密文件。" }
        return file.readBytes()
    }

    private fun encrypted(file: File, data: ByteArray): ByteArray {
        require(data.size <= 16 * 1024 * 1024 - 29) { "数据超过16 MiB加密文件上限" }
        val iv = ByteArray(12).also(random::nextBytes)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key(), "AES"), GCMParameterSpec(128, iv))
        cipher.updateAAD(file.name.toByteArray())
        return byteArrayOf(1) + iv + cipher.doFinal(data)
    }

    private fun decrypted(file: File, bytes: ByteArray): String {
        require(bytes.size in 30..16 * 1024 * 1024 && bytes[0] == 1.toByte()) { "加密文件格式无效" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(
            Cipher.DECRYPT_MODE,
            SecretKeySpec(key(), "AES"),
            GCMParameterSpec(128, bytes.copyOfRange(1, 13)),
        )
        cipher.updateAAD(file.name.toByteArray())
        return cipher.doFinal(bytes, 13, bytes.size - 13).toString(Charsets.UTF_8)
    }

    private fun read(file: File): String? {
        key()
        if (!file.exists()) return null
        return decrypted(file, boundedBytes(file))
    }

    private fun boundedBytes(file: File): ByteArray {
        require(file.length() <= 16 * 1024 * 1024) { "加密文件超过16 MiB" }
        return file.readBytes()
    }

    private fun syncDirectory() {
        FileChannel.open(directory.toPath(), StandardOpenOption.READ).use { it.force(true) }
    }

    private fun durableBytes(file: File, bytes: ByteArray) {
        FileOutputStream(file).use {
            it.write(bytes)
            it.fd.sync()
        }
    }

    private fun write(file: File, text: String) {
        val bytes = encrypted(file, text.toByteArray())
        check(directory.isDirectory || directory.mkdirs()) { "无法创建数据目录" }
        val temp = File(directory, "${file.name}.new")
        durableBytes(temp, bytes)
        Files.move(
            temp.toPath(),
            file.toPath(),
            StandardCopyOption.ATOMIC_MOVE,
            StandardCopyOption.REPLACE_EXISTING,
        )
        syncDirectory()
    }

    private fun digest(file: File): String =
        if (!file.exists()) "-"
        else
            MessageDigest.getInstance("SHA-256").digest(boundedBytes(file)).joinToString("") {
                "%02x".format(it.toInt() and 255)
            }

    private fun revision(): String = digest(workspaceFile) + ":" + digest(credentialFile)

    private fun recover() {
        key()
        if (!journalFile.exists()) return
        val journal = json.decodeFromString<ImportJournal>(checkNotNull(read(journalFile)))
        fun finish(target: File, stage: File, before: String, after: String) {
            val current = digest(target)
            check(current == before || current == after) { "导入事务目标已变化；原文件保持不动。" }
            if (current != after) {
                check(stage.exists() && digest(stage) == after) { "导入暂存文件缺失或损坏；未丢弃事务。" }
                decrypted(target, boundedBytes(stage))
                Files.move(
                    stage.toPath(),
                    target.toPath(),
                    StandardCopyOption.ATOMIC_MOVE,
                    StandardCopyOption.REPLACE_EXISTING,
                )
                syncDirectory()
            } else if (stage.exists()) {
                check(digest(stage) == after) { "导入暂存文件损坏" }
                Files.delete(stage.toPath())
                syncDirectory()
            }
        }
        finish(workspaceFile, workspaceStage, journal.workspaceBefore, journal.workspaceAfter)
        finish(credentialFile, credentialStage, journal.credentialsBefore, journal.credentialsAfter)
        try {
            Files.delete(journalFile.toPath())
            syncDirectory()
            recoveryWarning = null
        } catch (failure: java.io.IOException) {
            recoveryWarning = "导入已提交，但事务记录清理失败：${failure.message}"
        }
    }

    private fun requireWritableTransaction() {
        check(!journalFile.exists()) { checkNotNull(recoveryWarning) { "尚有未完成的导入事务" } }
    }

    fun workspace(): Workspace =
        synchronized(storageLock) {
            recover()
            read(workspaceFile)?.let { json.decodeFromString<Workspace>(it) } ?: Workspace()
        }

    fun credentials(): CredentialStore =
        synchronized(storageLock) {
            recover()
            read(credentialFile)?.let { json.decodeFromString<CredentialStore>(it) }
                ?: CredentialStore()
        }

    fun saveWorkspace(workspace: Workspace) =
        synchronized(storageLock) {
            recover()
            requireWritableTransaction()
            write(workspaceFile, json.encodeToString(workspace))
        }

    fun saveCredentials(credentials: CredentialStore) =
        synchronized(storageLock) {
            recover()
            requireWritableTransaction()
            write(credentialFile, json.encodeToString(credentials))
        }

    fun updateWorkspace(update: (Workspace) -> Workspace): Workspace =
        synchronized(storageLock) {
            val updated = update(workspace())
            requireWritableTransaction()
            write(workspaceFile, json.encodeToString(updated))
            updated
        }

    fun updateCredentials(update: (CredentialStore) -> CredentialStore): CredentialStore =
        synchronized(storageLock) {
            val updated = update(credentials())
            requireWritableTransaction()
            write(credentialFile, json.encodeToString(updated))
            updated
        }

    fun trust(): HostTrust =
        synchronized(storageLock) {
            recover()
            read(trustFile)?.let { json.decodeFromString<HostTrust>(it) } ?: HostTrust()
        }

    fun saveTrust(trust: HostTrust) =
        synchronized(storageLock) {
            recover()
            requireWritableTransaction()
            write(trustFile, json.encodeToString(trust))
        }

    private fun localImportCredentials(hosts: List<Host>, saved: CredentialStore): List<Credential> {
        val existing = saved.credentials.associateBy { it.id }
        return hosts.mapNotNull { host -> host.credentialId?.let(existing::get) }.distinctBy { it.id }
    }

    fun previewImport(payload: TransferPayload): ImportPreview =
        synchronized(storageLock) {
            val current = workspace()
            val saved = credentials()
            val (updatedWorkspace, updatedCredentials) = mergeImport(current, saved, payload)
            val hostsToInsert = updatedWorkspace.hosts.drop(current.hosts.size)
            val credentialsToInsert = updatedCredentials.credentials.drop(saved.credentials.size)
            val credentialIds = updatedCredentials.credentials.map { it.id }.toSet()
            val local = localImportCredentials(hostsToInsert, saved)
            val warnings = mutableListOf<String>()
            hostsToInsert.forEach { host ->
                if (host.identityFile.isNotEmpty())
                    warnings.add("${host.name}：保留原私钥文件引用，手机不会读取 ${host.identityFile}")
                if (host.proxyJump.isNotEmpty())
                    warnings.add("${host.name}：保留 ProxyJump 配置，Android 当前暂不支持此连接方式。")
                if (host.credentialId != null && host.credentialId !in credentialIds)
                    warnings.add("${host.name}：凭据 ${host.credentialId} 未传输且本机不存在，需手动补导。")
            }
            (credentialsToInsert + local)
                .filter { it.kind == "sshKey" && it.storedPrivateKey != true }
                .forEach { warnings.add("${it.name}：仅私钥文件引用，需在手机另行导入私钥。") }
            ImportPreview(
                payload,
                revision(),
                warnings,
                local,
                hostsToInsert,
                credentialsToInsert,
            )
        }

    internal fun prepareImport(
        preview: ImportPreview,
        localReferencesConfirmed: Boolean,
    ): Pair<Workspace, CredentialStore> =
        synchronized(storageLock) {
            val current = workspace()
            val saved = credentials()
            check(revision() == preview.revision) { "本机数据已更改，请重新预览导入。" }
            val (updatedWorkspace, updatedCredentials) =
                mergeImport(current, saved, preview.payload)
            val hostsToInsert = updatedWorkspace.hosts.drop(current.hosts.size)
            check(localReferencesConfirmed || localImportCredentials(hostsToInsert, saved).isEmpty()) {
                "请明确确认新主机将使用本机已有凭据。"
            }
            if (updatedWorkspace != current || updatedCredentials != saved) {
                requireWritableTransaction()
                val workspaceBytes =
                    encrypted(workspaceFile, json.encodeToString(updatedWorkspace).toByteArray())
                val credentialBytes =
                    encrypted(credentialFile, json.encodeToString(updatedCredentials).toByteArray())
                check(directory.isDirectory || directory.mkdirs()) { "无法创建数据目录" }
                durableBytes(workspaceStage, workspaceBytes)
                durableBytes(credentialStage, credentialBytes)
                syncDirectory()
                val journal =
                    ImportJournal(
                        digest(workspaceFile),
                        digest(credentialFile),
                        digest(workspaceStage),
                        digest(credentialStage),
                    )
                write(journalFile, json.encodeToString(journal))
            }
            updatedWorkspace to updatedCredentials
        }

    fun commitImport(preview: ImportPreview, localReferencesConfirmed: Boolean): ImportCommitted =
        synchronized(storageLock) {
            val (workspace, credentials) = prepareImport(preview, localReferencesConfirmed)
            recover()
            ImportCommitted(workspace, credentials, recoveryWarning)
        }

    fun automaticPassword(id: String, username: String): String =
        synchronized(storageLock) {
            val store = credentials()
            val credential = store.credentials.singleOrNull { it.id == id }
            check(
                credential != null &&
                    credential.kind == "password" &&
                    credential.username == username
            ) {
                "绑定凭据已更改或删除，请手动认证。"
            }
            checkNotNull(store.passwords[id]) { "绑定密码不可用，请手动认证。" }
        }
}
