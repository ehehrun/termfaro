package termfaro.kodify.vip

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.util.Base64
import java.util.UUID
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.filterNotNull
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test

/** Opt-in against the repository's real SSH2 protocol fixture, never a user's server. */
class SshConnectionIntegrationTest {
    @Test
    fun mixedPasswordOtpAutomaticallyUsesOnlyTheBoundDestinationPassword() = runBlocking {
        val port = System.getenv("TERMFARO_SSH_TEST_PORT")?.toIntOrNull()
        assumeTrue("Requires explicit loopback fixture", port != null)
        val root = Files.createTempDirectory("termfaro-android-password").toFile()
        val store = EncryptedStore(File(root, "data"), File(root, "security"))
        store.saveCredentials(
            CredentialStore(
                credentials = listOf(Credential("password", "password", "Bound", "otp")),
                passwords = mapOf("password" to "saved-password"),
            )
        )
        val host =
            Host(
                "test",
                "Fixture",
                "127.0.0.1",
                port!!,
                "old-account",
                "",
                emptyList(),
                "C:\\Users\\old\\.ssh\\id_ed25519",
                credentialId = "password",
                proxyJump = "",
                note = "",
                favorite = false,
            )
        val broker = AuthBroker()
        val transport = SshConnection(store, broker) { error(it) }
        val prompts = mutableListOf<AuthRequest>()
        val answers =
            launch(Dispatchers.Default) {
                broker.pending.filterNotNull().collect { request ->
                    prompts.add(request)
                    if (request.trust) broker.answer(request.id, AuthResponse(true))
                    else {
                        assertEquals(listOf("OTP 1:"), request.fields.map { it.label })
                        broker.answer(request.id, AuthResponse(true, listOf("123456")))
                    }
                }
            }
        try {
            withTimeout(30_000) { withContext(Dispatchers.IO) { transport.connect(host) } }
            assertEquals(1, prompts.count { !it.trust })
            assertTrue(prompts.none { request -> request.fields.any { it.label == "Password:" } })
        } finally {
            transport.close()
            answers.cancelAndJoin()
            root.deleteRecursively()
        }
    }

    @Test
    fun encryptedEd25519MultiRoundOtpPtySftpAndChangedKeyRejection() = runBlocking {
        val started = System.nanoTime()
        fun stage(name: String) {
            println("SSH fixture $name: ${(System.nanoTime()-started)/1_000_000} ms")
        }
        val port = System.getenv("TERMFARO_SSH_TEST_PORT")?.toIntOrNull()
        val fixture = System.getenv("TERMFARO_SSH_TEST_DIRECTORY")
        assumeTrue(
            "Enable only with the explicit loopback SSH fixture",
            port != null && fixture != null,
        )
        val root = Files.createTempDirectory("termfaro-android-ssh").toFile()
        val store = EncryptedStore(File(root, "data"), File(root, "security"))
        val credential =
            Credential(
                "sshKey",
                "key",
                "Encrypted key",
                "",
                identityFile = "",
                storedPrivateKey = true,
            )
        store.saveCredentials(
            CredentialStore(
                credentials = listOf(credential),
                private_keys = mapOf("key" to File(fixture!!, "user-key").readText()),
            )
        )
        val host =
            Host(
                "test",
                "Fixture",
                "127.0.0.1",
                port!!,
                "keyotp",
                "",
                emptyList(),
                "",
                credentialId = "key",
                proxyJump = "",
                note = "",
                favorite = false,
            )
        val broker = AuthBroker()
        val notices = mutableListOf<String>()
        val transport = SshConnection(store, broker) { notices.add(it) }
        val prompts = mutableListOf<AuthRequest>()
        val answers =
            launch(Dispatchers.Default) {
                var previous = ""
                broker.pending.filterNotNull().collect { request ->
                    if (request.id != previous) {
                        previous = request.id
                        prompts.add(request)
                        val values =
                            when {
                                request.trust -> emptyList()
                                request.title == "私钥口令" -> listOf("fixture-passphrase")
                                request.fields.map { it.label } == listOf("OTP 1:") ->
                                    listOf("123456")
                                request.fields.map { it.label } == listOf("OTP 2:", "Label:") ->
                                    listOf("654321", "device")
                                else ->
                                    error(
                                        "Unexpected authentication request: ${request.title}, ${request.fields.map{it.label}}"
                                    )
                            }
                        broker.answer(request.id, AuthResponse(true, values))
                    }
                }
            }
        var reader: Job? = null
        suspend fun receiveUntil(marker: String, limit: Int = 4096): ByteArray {
            val buffer = ByteArrayOutputStream()
            withTimeout(30_000) {
                while (true) {
                    buffer.write(transport.output.receive())
                    check(buffer.size() <= limit)
                    if (buffer.toByteArray().toString(Charsets.UTF_8).endsWith(marker)) break
                }
            }
            return buffer.toByteArray()
        }
        try {
            withTimeout(30_000) { withContext(Dispatchers.IO) { transport.connect(host) } }
            stage("authenticated")
            reader = launch(Dispatchers.IO) { transport.readTerminal() }
            assertEquals("READYSIZE:80x24", receiveUntil("SIZE:80x24").toString(Charsets.UTF_8))
            stage("initial output")
            assertEquals(1, prompts.count { it.trust })
            assertTrue(prompts.any { it.title == "私钥口令" })
            assertTrue(
                prompts.any {
                    it.fields.map { f -> f.label } == listOf("OTP 2:", "Label:") &&
                        it.fields[1].echo
                }
            )
            transport.write("中文\u001b[A\r".toByteArray())
            assertEquals("中文\u001b[A\r", receiveUntil("\r").toString(Charsets.UTF_8))
            val resizeStarted = System.nanoTime()
            transport.resize(132, 42)
            assertEquals("SIZE:132x42", receiveUntil("SIZE:132x42").toString(Charsets.UTF_8))
            assertTrue(
                "PTY resize must not wait for the channel-open timeout",
                System.nanoTime() - resizeStarted < 5_000_000_000L,
            )
            stage("terminal input and resize")
            withContext(Dispatchers.IO) {
                val (path, files) = transport.list(".")
                assertEquals("/", path)
                assertTrue(files.any { it.name == "seed.txt" })
                assertTrue(files.any { it.name == "folder" && it.directory })
                val name = "literal*?\\name-${UUID.randomUUID()}.txt"
                transport.upload(
                    path,
                    name,
                    ByteArrayInputStream("upload-payload".toByteArray()),
                    false,
                )
                assertTrue(transport.list(path).second.any { it.name == name })
                val downloaded = ByteArrayOutputStream()
                transport.download("/$name", downloaded)
                assertEquals("upload-payload", downloaded.toString("UTF-8"))
                assertThrows(IllegalStateException::class.java) {
                    transport.upload(
                        path,
                        "seed.txt",
                        ByteArrayInputStream("replacement".toByteArray()),
                        false,
                    )
                }
                val original = ByteArrayOutputStream()
                transport.download("/seed.txt", original)
                assertEquals("original-seed", original.toString("UTF-8"))
            }
            transport.write("BURST".toByteArray())
            stage("SFTP verified")
            val burst = receiveUntil("BURST-DONE", 2 * 1024 * 1024 + 100)
            assertEquals(2 * 1024 * 1024 + 10, burst.size)
            assertTrue(burst.take(2 * 1024 * 1024).all { it == 'X'.code.toByte() })
            assertTrue(notices.isEmpty())
            stage("2 MiB output verified")
        } finally {
            transport.close()
            reader?.cancelAndJoin()
            answers.cancelAndJoin()
            stage("closed")
        }
        try {
            val known = store.trust().keys.single()
            val wrong = Base64.getDecoder().decode(known.key)
            wrong[wrong.lastIndex] = (wrong.last().toInt() xor 1).toByte()
            store.saveTrust(
                HostTrust(listOf(known.copy(key = Base64.getEncoder().encodeToString(wrong))))
            )
            val changedBroker = AuthBroker()
            val changed = SshConnection(store, changedBroker) { error(it) }
            try {
                val failure = assertThrows(Exception::class.java) { changed.connect(host) }
                assertTrue(
                    generateSequence<Throwable>(failure) { it.cause }
                        .any { it.message?.contains("主机密钥已变化") == true }
                )
                assertNull(changedBroker.pending.value)
                stage("changed key rejected")
            } finally {
                changed.close()
            }
        } finally {
            root.deleteRecursively()
        }
    }
}
