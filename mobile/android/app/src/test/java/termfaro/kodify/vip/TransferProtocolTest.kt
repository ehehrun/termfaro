package termfaro.kodify.vip

import java.io.File
import java.math.BigInteger
import java.security.*
import java.security.spec.*
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.crypto.AEADBadTagException
import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Test

class TransferProtocolTest {
    private val vectorFile = File(checkNotNull(System.getProperty("termfaro.transfer.vector")))
    private val vector = Json.parseToJsonElement(vectorFile.readText()).jsonObject

    private fun value(name: String) = vector.getValue(name).jsonPrimitive.content

    private fun hex(text: String) = text.chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    @Test
    fun sharedVectorMatchesP256HkdfCodeAndAllThreeFrameKinds() {
        val offer = TransferOffer.parse(value("qr"))
        val parameters =
            AlgorithmParameters.getInstance("EC")
                .apply { init(ECGenParameterSpec("secp256r1")) }
                .getParameterSpec(ECParameterSpec::class.java)
        val privateKey =
            KeyFactory.getInstance("EC")
                .generatePrivate(
                    ECPrivateKeySpec(BigInteger(value("clientPrivateKeyHex"), 16), parameters)
                )
        val pair =
            KeyPair(
                TransferCrypto.decodePublic(
                    Base64.getUrlDecoder().decode(value("clientPublicKey"))
                ),
                privateKey,
            )
        val crypto = TransferCrypto(offer, pair)
        try {
            assertEquals(value("code"), crypto.confirmationCode(hex(value("challengeHex"))))
            assertEquals(
                value("confirmationPlaintext"),
                crypto.open("confirm", hex(value("confirmationFrameHex"))).toString(Charsets.UTF_8),
            )
            assertArrayEquals(hex(value("baseHex")), crypto.base)
            assertArrayEquals(
                hex(value("helloProofHex")),
                crypto.seal("hello", ByteArray(0), ByteArray(12) { it.toByte() }),
            )
            assertEquals(
                value("plaintext"),
                crypto.open("payload", hex(value("payloadFrameHex"))).toString(Charsets.UTF_8),
            )
            assertArrayEquals(
                hex(value("receiptFrameHex")),
                crypto.seal(
                    "receipt",
                    value("receiptPlaintext").toByteArray(),
                    ByteArray(12) { (it + 24).toByte() },
                ),
            )
            assertThrows(AEADBadTagException::class.java) {
                crypto.open("receipt", hex(value("payloadFrameHex")))
            }
        } finally {
            crypto.close()
        }
    }

    @Test
    fun legacyQrUsesTheSameAuthenticatedPairingIdentity() {
        val current = TransferOffer.parse(value("qr"))
        val legacy = TransferOffer.parse(value("qr").replace("termfaro://", "termato://"))
        assertEquals(current.address, legacy.address)
        assertEquals(current.port, legacy.port)
        assertArrayEquals(current.id, legacy.id)
        assertArrayEquals(current.publicKey, legacy.publicKey)
        val pair = TransferCrypto.generatePair()
        val currentCrypto = TransferCrypto(current, pair)
        val legacyCrypto = TransferCrypto(legacy, pair)
        try {
            assertArrayEquals(currentCrypto.base, legacyCrypto.base)
            assertArrayEquals(
                currentCrypto.seal("hello", ByteArray(0), ByteArray(12)),
                legacyCrypto.seal("hello", ByteArray(0), ByteArray(12)),
            )
        } finally {
            currentCrypto.close()
            legacyCrypto.close()
        }
    }

    @Test
    fun qrRejectsUnknownDuplicateExternalDnsAndOffCurveKeys() {
        val qr = value("qr")
        listOf(
                qr + "&id=" + value("sessionId"),
                qr + "&unknown=1",
                qr.replace("127.0.0.1", "example.com"),
                qr.replace("127.0.0.1", "8.8.8.8"),
                qr.replace("v=1", "v=2"),
            )
            .forEach { bad ->
                assertThrows(IllegalArgumentException::class.java) { TransferOffer.parse(bad) }
            }
        val offCurve = ByteArray(65).also { it[0] = 4 }
        assertThrows(IllegalArgumentException::class.java) { TransferCrypto.decodePublic(offCurve) }
    }

    private fun peer(mode: String, test: (TransferSession, java.io.BufferedReader) -> Unit) {
        val script = File.createTempFile("termfaro-transfer-peer-", ".cjs")
        script.writeBytes(
            checkNotNull(javaClass.getResourceAsStream("/transfer-server.cjs")).use {
                it.readBytes()
            }
        )
        val process =
            ProcessBuilder("node", script.path, vectorFile.path, mode)
                .redirectError(ProcessBuilder.Redirect.INHERIT)
                .start()
        val output = process.inputStream.bufferedReader()
        val port = checkNotNull(output.readLine()).toInt()
        val session =
            TransferSession(TransferOffer.parse(value("qr").replace("port=54321", "port=$port")))
        try {
            test(session, output)
        } finally {
            session.close()
            process.destroy()
            if (!process.waitFor(3, TimeUnit.SECONDS)) process.destroyForcibly()
            script.delete()
        }
    }

    @Test
    fun realTcpPeerAuthenticatesPayloadAndImportedReceipt() =
        peer("payload") { session, output ->
            val code = session.connect()
            assertTrue(code.matches(Regex("[0-9]{6}")))
            assertEquals("code:$code", output.readLine())
            val payload = session.receive()
            assertEquals("host-one", payload.hosts.single().id)
            assertEquals("test-only-password", payload.passwords["password-one"])
            session.receipt("imported")
            assertEquals("imported", output.readLine())
        }

    @Test
    fun realTcpPeerTamperAndOversizeAreErrors() {
        peer("confirm-tamper") { session, _ ->
            assertThrows(AEADBadTagException::class.java) { session.connect() }
        }
        peer("tamper") { session, _ ->
            session.connect()
            assertThrows(AEADBadTagException::class.java) { session.receive() }
        }
        peer("oversize") { session, _ ->
            session.connect()
            assertThrows(IllegalArgumentException::class.java) { session.receive() }
        }
    }

    @Test
    fun lostReceiptCannotRollBackDurablyImportedData() =
        peer("receipt-fail") { session, _ ->
            session.connect()
            val payload = session.receive()
            val root = java.nio.file.Files.createTempDirectory("termfaro-receipt-failure").toFile()
            try {
                val store = EncryptedStore(File(root, "data"), File(root, "security"))
                store.commitImport(store.previewImport(payload), false)
                assertThrows(java.io.IOException::class.java) { session.receive() }
                assertThrows(java.io.IOException::class.java) { session.receipt("imported") }
                val reopened = EncryptedStore(File(root, "data"), File(root, "security"))
                assertEquals(payload.hosts, reopened.workspace().hosts)
                assertEquals(payload.passwords, reopened.credentials().passwords)
            } finally {
                root.deleteRecursively()
            }
        }

    @Test
    fun cancellationClosesBlockedReadPromptly() =
        peer("cancel") { session, _ ->
            session.connect()
            val executor = Executors.newSingleThreadExecutor()
            try {
                val reading =
                    executor.submit<Throwable?> {
                        try {
                            session.receive()
                            null
                        } catch (error: Exception) {
                            error
                        }
                    }
                session.close()
                assertTrue(reading.get(2, TimeUnit.SECONDS) is java.io.IOException)
            } finally {
                executor.shutdownNow()
            }
        }
}
