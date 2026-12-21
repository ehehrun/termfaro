package termfaro.kodify.vip

import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Test

class TransferStoreTest {
    private val payload =
        Json.decodeFromString<TransferPayload>(
            Json.parseToJsonElement(
                    File(checkNotNull(System.getProperty("termfaro.transfer.vector"))).readText()
                )
                .jsonObject
                .getValue("plaintext")
                .jsonPrimitive
                .content
        )

    private fun fixture(test: (File, File, EncryptedStore) -> Unit) {
        val root = Files.createTempDirectory("termfaro-transfer-store").toFile()
        try {
            val data = File(root, "data")
            val key = File(root, "security")
            test(data, key, EncryptedStore(data, key))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun commitPreservesOriginalIdsFieldsThemeAndUnrelatedRecords() = fixture { data, _, store ->
        val local = payload.hosts.single().copy(id = "local", credentialId = null, name = "Local")
        val theme =
            Json.parseToJsonElement(
                "{\"id\":\"original\",\"terminal\":{\"background\":\"#aAbBcC\"}}"
            )
        val transferred =
            payload.copy(
                hosts =
                    listOf(
                        payload.hosts
                            .single()
                            .copy(
                                theme = theme,
                                identityFile = "C:\\Original\\key",
                                createdAt = 7,
                                lastUsedAt = 8,
                                startupCommand = "printf '%s\\n' 'startup 原文'\r\npwd",
                            )
                    )
            )
        val snippets =
            Json.parseToJsonElement("[{\"id\":\"original-snippet\",\"command\":\"echo hello\"}]")
                as JsonArray
        store.saveWorkspace(Workspace(hosts = listOf(local), snippets = snippets))
        val preview = store.previewImport(transferred)
        assertTrue(preview.warnings.any { it.contains("C:\\Original") })
        val result = store.commitImport(preview, false)
        assertEquals(transferred.hosts.single(), result.workspace.hosts.last())
        assertEquals(local, result.workspace.hosts.first())
        assertEquals(snippets, result.workspace.snippets)
        assertEquals(transferred.credentials, result.credentials.credentials)
        assertEquals(transferred.passwords, result.credentials.passwords)
        val first = data.listFiles()!!.associate { it.name to it.readBytes().toList() }
        val repeated = store.previewImport(
            transferred.copy(
                hosts = transferred.hosts.map { it.copy(name = "Different host") },
                credentials = transferred.credentials.map { it.copy(name = "Different credential") },
                passwords = transferred.passwords.mapValues { "different password" },
            )
        )
        assertEquals(0, repeated.newHosts)
        assertEquals(0, repeated.newCredentials)
        assertEquals(1, repeated.skippedHosts)
        assertEquals(1, repeated.skippedCredentials)
        assertTrue(repeated.localCredentials.isEmpty())
        assertTrue(repeated.warnings.isEmpty())
        val unchanged = store.commitImport(repeated, false)
        assertEquals(result.workspace, unchanged.workspace)
        assertEquals(result.credentials, unchanged.credentials)
        assertEquals(first, data.listFiles()!!.associate { it.name to it.readBytes().toList() })
    }

    @Test
    fun changedPreviewDoesNotWrite() = fixture { data, _, store ->
        store.commitImport(store.previewImport(payload), false)
        val preview =
            store.previewImport(
                payload.copy(hosts = listOf(payload.hosts.single().copy(id = "new-host")))
            )
        store.updateWorkspace {
            it.copy(
                hosts = it.hosts + payload.hosts.single().copy(id = "another", credentialId = null)
            )
        }
        val changed = data.listFiles()!!.associate { it.name to it.readBytes().toList() }
        assertThrows(IllegalStateException::class.java) { store.commitImport(preview, false) }
        assertEquals(changed, data.listFiles()!!.associate { it.name to it.readBytes().toList() })
    }

    @Test
    fun referencingUntransferredLocalCredentialRequiresExplicitConfirmation() =
        fixture { _, _, store ->
            store.saveCredentials(
                CredentialStore(credentials = payload.credentials, passwords = payload.passwords)
            )
            val incoming = payload.copy(credentials = emptyList(), passwords = emptyMap())
            val preview = store.previewImport(incoming)
            assertEquals(payload.credentials, preview.localCredentials)
            assertThrows(IllegalStateException::class.java) { store.commitImport(preview, false) }
            assertTrue(store.workspace().hosts.isEmpty())
            store.commitImport(preview, true)
            assertEquals(incoming.hosts, store.workspace().hosts)
            val repeated = store.previewImport(incoming)
            assertEquals(1, repeated.skippedHosts)
            assertTrue(repeated.localCredentials.isEmpty())
            store.commitImport(repeated, false)
        }

    @Test
    fun skippedCredentialRequiresConsentOnlyForNewHostsUsingItsLocalRecord() =
        fixture { data, key, store ->
            val localHost = payload.hosts.single().copy(name = "Local host")
            val receivedCredential = payload.credentials.single()
            val localCredential = receivedCredential.copy(name = "Local credential", username = "local-login")
            val newHost = payload.hosts.single().copy(id = "new-host")
            val newCredential = receivedCredential.copy(id = "new-credential")
            store.saveWorkspace(Workspace(hosts = listOf(localHost)))
            store.saveCredentials(
                CredentialStore(
                    credentials = listOf(localCredential),
                    passwords = mapOf(localCredential.id to "local password"),
                )
            )
            val preview = store.previewImport(
                payload.copy(
                    hosts = payload.hosts + newHost,
                    credentials = payload.credentials + newCredential,
                    passwords = payload.passwords + (newCredential.id to "new password"),
                )
            )
            assertEquals(listOf(newHost), preview.hostsToInsert)
            assertEquals(listOf(newCredential), preview.credentialsToInsert)
            assertEquals(listOf(localCredential), preview.localCredentials)
            assertEquals(1, preview.skippedHosts)
            assertEquals(1, preview.skippedCredentials)
            val before = data.listFiles()!!.associate { it.name to it.readBytes().toList() }
            assertThrows(IllegalStateException::class.java) { store.commitImport(preview, false) }
            assertEquals(before, data.listFiles()!!.associate { it.name to it.readBytes().toList() })
            store.commitImport(preview, true)
            val reopened = EncryptedStore(data, key)
            assertEquals(listOf(localHost, newHost), reopened.workspace().hosts)
            assertEquals(listOf(localCredential, newCredential), reopened.credentials().credentials)
            assertEquals(
                mapOf(localCredential.id to "local password", newCredential.id to "new password"),
                reopened.credentials().passwords,
            )
        }

    @Test
    fun malformedSkippedRecordsStillFailValidation() = fixture { data, _, store ->
        store.commitImport(store.previewImport(payload), false)
        val before = data.listFiles()!!.associate { it.name to it.readBytes().toList() }
        val malformed = listOf(
            payload.copy(hosts = payload.hosts + payload.hosts),
            payload.copy(credentials = payload.credentials + payload.credentials),
            payload.copy(hosts = payload.hosts.map { it.copy(port = 0) }),
            payload.copy(passwords = emptyMap()),
        )
        for (incoming in malformed)
            assertThrows(IllegalArgumentException::class.java) { store.previewImport(incoming) }
        assertEquals(before, data.listFiles()!!.associate { it.name to it.readBytes().toList() })
    }

    @Test
    fun newCredentialsCannotOverwriteOrphanedSecrets() = fixture { data, _, store ->
        val id = payload.credentials.single().id
        val orphanedStores = listOf(
            CredentialStore(passwords = mapOf(id to "local password")),
            CredentialStore(private_keys = mapOf(id to "local private key")),
        )
        for (saved in orphanedStores) {
            store.saveCredentials(saved)
            val before = data.listFiles()!!.associate { it.name to it.readBytes().toList() }
            assertThrows(IllegalStateException::class.java) { store.previewImport(payload) }
            assertEquals(before, data.listFiles()!!.associate { it.name to it.readBytes().toList() })
        }
    }

    @Test
    fun jumpserverValidatesTheActualCredentialOnlyForNewHosts() = fixture { _, _, store ->
        val host = payload.hosts.single()
        val credential = payload.credentials.single()
        store.saveWorkspace(Workspace(hosts = listOf(host)))
        store.saveCredentials(
            CredentialStore(
                credentials = listOf(credential.copy(username = "local@account")),
                passwords = payload.passwords,
            )
        )
        val jump = host.copy(jumpserver = Jumpserver("asset", "account"))
        val preview = store.previewImport(payload.copy(hosts = listOf(jump)))
        assertEquals(1, preview.skippedHosts)
        assertTrue(preview.localCredentials.isEmpty())
        store.commitImport(preview, false)
        assertThrows(IllegalArgumentException::class.java) {
            store.previewImport(payload.copy(hosts = listOf(jump.copy(id = "new-host"))))
        }
    }

    @Test
    fun interruptedTwoFileCommitRecoversBeforeAnyRead() = fixture { data, key, store ->
        val local = payload.hosts.single().copy(id = "local", credentialId = null)
        store.saveWorkspace(Workspace(hosts = listOf(local)))
        store.prepareImport(store.previewImport(payload), false)
        val stage =
            data.listFiles()!!.single {
                it.name.startsWith("76491e50") && it.name.endsWith(".import")
            }
        Files.move(
            stage.toPath(),
            File(data, stage.name.removeSuffix(".import")).toPath(),
            StandardCopyOption.ATOMIC_MOVE,
            StandardCopyOption.REPLACE_EXISTING,
        )
        val reopened = EncryptedStore(data, key)
        assertEquals(payload.credentials, reopened.credentials().credentials)
        assertEquals(listOf(local) + payload.hosts, reopened.workspace().hosts)
        assertTrue(
            data.listFiles()!!.none {
                it.name.endsWith(".import") || it.name.startsWith("a2e0c243")
            }
        )
    }

    @Test
    fun journalOnlyMissingKeyNeverCreatesAReplacement() = fixture { data, key, store ->
        store.prepareImport(store.previewImport(payload), false)
        val before = data.listFiles()!!.associate { it.name to it.readBytes().toList() }
        File(key, "device.key").delete()
        assertThrows(IllegalStateException::class.java) { EncryptedStore(data, key).workspace() }
        assertFalse(File(key, "device.key").exists())
        assertEquals(before, data.listFiles()!!.associate { it.name to it.readBytes().toList() })
    }

    @Test
    fun damagedStageStopsRecoveryAndPreservesTheTransaction() = fixture { data, key, store ->
        store.prepareImport(store.previewImport(payload), false)
        val stage =
            data.listFiles()!!.single {
                it.name.startsWith("a42245c3") && it.name.endsWith(".import")
            }
        val bytes = stage.readBytes()
        bytes[bytes.lastIndex] = (bytes.last().toInt() xor 1).toByte()
        stage.writeBytes(bytes)
        assertThrows(IllegalStateException::class.java) { EncryptedStore(data, key).credentials() }
        assertTrue(data.listFiles()!!.any { it.name.startsWith("a2e0c243") })
        assertArrayEquals(bytes, stage.readBytes())
    }

    @Test
    fun concurrentUsageUpdatesCannotEraseImportedHosts() = fixture { data, key, store ->
        val recreatedStore = EncryptedStore(data, key)
        val local = payload.hosts.single().copy(id = "local", credentialId = null)
        store.saveWorkspace(Workspace(hosts = listOf(local)))
        val executor = Executors.newFixedThreadPool(2)
        try {
            val first = executor.submit {
                repeat(20) {
                    recreatedStore.updateWorkspace { current ->
                        current.copy(
                            hosts =
                                current.hosts.map {
                                    if (it.id == "local") it.copy(lastUsedAt = 42) else it
                                }
                        )
                    }
                }
            }
            val second = executor.submit {
                repeat(20) {
                    val preview = store.previewImport(payload)
                    try {
                        store.commitImport(preview, false)
                    } catch (error: IllegalStateException) {
                        if (!error.message!!.contains("数据已更改")) throw error
                    }
                }
            }
            first.get(10, TimeUnit.SECONDS)
            second.get(10, TimeUnit.SECONDS)
            store.commitImport(store.previewImport(payload), false)
            assertEquals(setOf("local", "host-one"), store.workspace().hosts.map { it.id }.toSet())
            assertEquals(42L, store.workspace().hosts.first().lastUsedAt)
        } finally {
            executor.shutdownNow()
        }
    }
}
