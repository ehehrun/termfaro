package termfaro.kodify.vip

import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import javax.crypto.AEADBadTagException
import kotlinx.serialization.json.Json
import org.junit.Assert.*
import org.junit.Test

class EncryptedStoreTest {
    private fun fixture(test: (File, File, EncryptedStore) -> Unit) {
        val root = Files.createTempDirectory("termfaro-android-store").toFile()
        try {
            val data = File(root, "data")
            val security = File(root, "security")
            test(data, security, EncryptedStore(data, security))
        } finally {
            root.deleteRecursively()
        }
    }

    private val host =
        Host(
            "host-1",
            "主机",
            "127.0.0.1",
            2222,
            "alice",
            "group",
            listOf("prod"),
            "",
            credentialId = "c1",
            proxyJump = "",
            note = "verbatim",
            favorite = true,
            theme =
                Json.parseToJsonElement(
                    "{\"id\":\"custom\",\"terminal\":{\"background\":\"#111111\"}}"
                ),
            createdAt = 42,
            startupCommand = "printf '%s\\n' 'startup 原文'\r\npwd",
            idleTimeoutMinutes = 45,
        )

    @Test
    fun encryptedRoundTripPreservesOriginalFieldsAndDeviceBoundary() =
        fixture { data, security, store ->
            val workspace =
                Workspace(
                    hosts = listOf(host),
                    serialConnections =
                        Json.parseToJsonElement("[{\"id\":\"serial-1\",\"port\":\"COM1\"}]")
                            as kotlinx.serialization.json.JsonArray,
                )
            store.saveWorkspace(workspace)
            store.saveCredentials(
                CredentialStore(
                    credentials = listOf(Credential("password", "c1", "password", "alice")),
                    passwords = mapOf("c1" to "sensitive-password"),
                )
            )
            val reopened = EncryptedStore(data, security)
            assertEquals(workspace, reopened.workspace())
            assertEquals("sensitive-password", reopened.automaticPassword("c1", "alice"))
            assertEquals(setOf("device.key"), security.listFiles()!!.map { it.name }.toSet())
            assertEquals(
                "rw-------",
                PosixFilePermissions.toString(
                    Files.getPosixFilePermissions(File(security, "device.key").toPath())
                ),
            )
            data.listFiles()!!.forEach {
                assertFalse(it.readBytes().toString(Charsets.UTF_8).contains("sensitive-password"))
                assertFalse(it.readBytes().toString(Charsets.UTF_8).contains("hostname"))
            }
        }

    @Test
    fun missingKeyNeverReplacesCiphertextOrCreatesAnotherKey() = fixture { data, security, store ->
        store.saveWorkspace(Workspace(hosts = listOf(host)))
        val file = data.listFiles()!!.single()
        val ciphertext = file.readBytes()
        File(security, "device.key").delete()
        assertThrows(IllegalStateException::class.java) {
            EncryptedStore(data, security).workspace()
        }
        assertThrows(IllegalStateException::class.java) {
            EncryptedStore(data, security).saveWorkspace(Workspace())
        }
        assertArrayEquals(ciphertext, file.readBytes())
        assertFalse(File(security, "device.key").exists())
    }

    @Test
    fun damagedKeyAndTamperedCiphertextRemainUntouched() = fixture { data, security, store ->
        store.saveWorkspace(Workspace(hosts = listOf(host)))
        val file = data.listFiles()!!.single()
        val ciphertext = file.readBytes()
        val key = File(security, "device.key")
        val original = key.readBytes()
        key.writeBytes(byteArrayOf(1, 2, 3))
        assertThrows(IllegalStateException::class.java) {
            EncryptedStore(data, security).workspace()
        }
        assertThrows(IllegalStateException::class.java) {
            EncryptedStore(data, security).saveWorkspace(Workspace())
        }
        assertArrayEquals(byteArrayOf(1, 2, 3), key.readBytes())
        assertArrayEquals(ciphertext, file.readBytes())
        key.writeBytes(original)
        ciphertext[ciphertext.lastIndex] = (ciphertext.last().toInt() xor 1).toByte()
        file.writeBytes(ciphertext)
        assertThrows(AEADBadTagException::class.java) { EncryptedStore(data, security).workspace() }
        assertArrayEquals(ciphertext, file.readBytes())
    }

    @Test
    fun changedAccountCannotReceiveOldAutomaticPassword() = fixture { _, _, store ->
        store.saveCredentials(
            CredentialStore(
                credentials = listOf(Credential("password", "c1", "password", "bob")),
                passwords = mapOf("c1" to "secret"),
            )
        )
        assertThrows(IllegalStateException::class.java) { store.automaticPassword("c1", "alice") }
        assertEquals("secret", store.automaticPassword("c1", "bob"))
    }

    @Test
    fun oversizedCiphertextFailsBeforeReadingOrWriting() = fixture { data, _, store ->
        store.saveWorkspace(Workspace())
        val file = data.listFiles()!!.single()
        java.io.RandomAccessFile(file, "rw").use { it.setLength(16 * 1024 * 1024 + 1L) }
        assertThrows(IllegalArgumentException::class.java) { store.workspace() }
        assertEquals(16 * 1024 * 1024 + 1L, file.length())
    }
}
