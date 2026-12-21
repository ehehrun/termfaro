package termfaro.kodify.vip

import java.io.DataOutputStream
import java.math.BigInteger
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URI
import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction
import java.security.*
import java.security.interfaces.ECPublicKey
import java.security.spec.*
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

@Serializable
data class TransferPayload(
    val version: Int,
    val hosts: List<Host>,
    val credentials: List<Credential>,
    val passwords: Map<String, String>,
    val private_keys: Map<String, String>,
)

@Serializable
private data class TransferHello(val version: Int, val sessionId: String, val publicKey: String)

@Serializable private data class TransferReceipt(val status: String)

@Serializable private data class TransferConfirmation(val challenge: String)

data class TransferOffer(
    val address: String,
    val port: Int,
    val id: ByteArray,
    val publicKey: ByteArray,
) {
    companion object {
        fun parse(text: String): TransferOffer {
            require(text.length <= 4096) { "配对二维码过长" }
            val uri =
                try {
                    URI(text)
                } catch (failure: java.net.URISyntaxException) {
                    throw IllegalArgumentException("配对二维码格式无效", failure)
                }
            require(
                (uri.scheme == "termfaro" || uri.scheme == "termato") &&
                    uri.host == "transfer" &&
                    uri.rawPath.isNullOrEmpty() &&
                    uri.rawFragment == null &&
                    uri.rawUserInfo == null &&
                    uri.port == -1
            ) {
                "不是有效的 Termfaro 配对二维码"
            }
            val parameters =
                checkNotNull(uri.rawQuery) { "配对参数缺失" }
                    .split('&')
                    .map { part ->
                        val pair = part.split('=', limit = 2)
                        require(pair.size == 2) { "配对参数无效" }
                        pair[0] to pair[1]
                    }
            require(
                parameters.map { it.first }.toSet() ==
                    setOf("v", "address", "port", "id", "publicKey") && parameters.size == 5
            ) {
                "配对参数重复或不受支持"
            }
            val values = parameters.toMap()
            require(values.getValue("v") == "1") { "不支持的配对版本" }
            val address = values.getValue("address")
            val parts = address.split('.')
            require(
                parts.size == 4 &&
                    parts.all { it.matches(Regex("0|[1-9][0-9]{0,2}")) && it.toInt() in 0..255 }
            ) {
                "配对地址必须是本地 IPv4 地址"
            }
            val octets = parts.map { it.toInt() }
            require(
                octets[0] == 10 ||
                    octets[0] == 127 ||
                    (octets[0] == 172 && octets[1] in 16..31) ||
                    (octets[0] == 192 && octets[1] == 168) ||
                    (octets[0] == 169 && octets[1] == 254)
            ) {
                "配对地址必须位于本地网络"
            }
            val port = values.getValue("port").toIntOrNull()
            require(
                port != null && port in 1..65535 && port.toString() == values.getValue("port")
            ) {
                "配对端口无效"
            }
            val id = values.getValue("id")
            require(id.matches(Regex("[0-9a-f]{32}"))) { "配对会话 ID 无效" }
            val publicText = values.getValue("publicKey")
            require(publicText.matches(Regex("[A-Za-z0-9_-]{87}"))) { "配对公钥无效" }
            val publicKey = Base64.getUrlDecoder().decode(publicText)
            TransferCrypto.decodePublic(publicKey)
            return TransferOffer(
                address,
                port,
                id.chunked(2).map { it.toInt(16).toByte() }.toByteArray(),
                publicKey,
            )
        }
    }
}

class TransferCrypto(offer: TransferOffer, pair: KeyPair = generatePair()) {
    val publicKey = encodePublic(pair.public as ECPublicKey)
    // Version 1 retains the original transcript for existing paired peers.
    val base = LEGACY_V1_CONTEXT + offer.id + offer.publicKey + publicKey
    private val key: ByteArray

    init {
        val agreement = KeyAgreement.getInstance("ECDH")
        agreement.init(pair.private)
        agreement.doPhase(decodePublic(offer.publicKey), true)
        val shared = agreement.generateSecret()
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(offer.id, "HmacSHA256"))
        val extract = mac.doFinal(shared)
        shared.fill(0)
        mac.init(SecretKeySpec(extract, "HmacSHA256"))
        key = mac.doFinal(base + byteArrayOf(1))
        extract.fill(0)
    }

    fun confirmationCode(challenge: ByteArray): String {
        require(challenge.size == 32) { "配对挑战长度无效" }
        val digest =
            MessageDigest.getInstance("SHA-256")
                .digest(key + base + "confirm".toByteArray() + challenge)
        val value =
            (digest[0].toLong() and 255 shl 24) or
                (digest[1].toLong() and 255 shl 16) or
                (digest[2].toLong() and 255 shl 8) or
                (digest[3].toLong() and 255)
        return (value % 1_000_000).toString().padStart(6, '0')
    }

    fun seal(
        kind: String,
        plaintext: ByteArray,
        nonce: ByteArray = ByteArray(12).also(SecureRandom()::nextBytes),
    ): ByteArray {
        require(plaintext.size <= MAX_FRAME - 28 && nonce.size == 12) { "传输数据超过大小限制" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
        cipher.updateAAD(base + kind.toByteArray())
        return nonce + cipher.doFinal(plaintext)
    }

    fun open(kind: String, bytes: ByteArray): ByteArray {
        require(bytes.size in 28..MAX_FRAME) { "加密传输数据大小无效" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(
            Cipher.DECRYPT_MODE,
            SecretKeySpec(key, "AES"),
            GCMParameterSpec(128, bytes.copyOfRange(0, 12)),
        )
        cipher.updateAAD(base + kind.toByteArray())
        return cipher.doFinal(bytes, 12, bytes.size - 12)
    }

    fun close() {
        key.fill(0)
    }

    companion object {
        const val MAX_FRAME = 16 * 1024 * 1024
        private val LEGACY_V1_CONTEXT = "termato-transfer-v1\u0000".toByteArray()

        private fun parameters(): ECParameterSpec =
            AlgorithmParameters.getInstance("EC")
                .apply { init(ECGenParameterSpec("secp256r1")) }
                .getParameterSpec(ECParameterSpec::class.java)

        fun generatePair(): KeyPair =
            KeyPairGenerator.getInstance("EC")
                .apply { initialize(ECGenParameterSpec("secp256r1")) }
                .generateKeyPair()

        fun decodePublic(bytes: ByteArray): PublicKey {
            require(bytes.size == 65 && bytes[0] == 4.toByte()) { "P-256 公钥格式无效" }
            val params = parameters()
            val field = params.curve.field as ECFieldFp
            val p = field.p
            val x = BigInteger(1, bytes.copyOfRange(1, 33))
            val y = BigInteger(1, bytes.copyOfRange(33, 65))
            require(
                x < p &&
                    y < p &&
                    y.multiply(y).mod(p) ==
                        x.pow(3).add(params.curve.a.multiply(x)).add(params.curve.b).mod(p)
            ) {
                "P-256 公钥不在曲线上"
            }
            return KeyFactory.getInstance("EC")
                .generatePublic(ECPublicKeySpec(ECPoint(x, y), params))
        }

        fun encodePublic(key: ECPublicKey): ByteArray {
            fun coordinate(value: BigInteger): ByteArray {
                val bytes = value.toByteArray()
                return if (bytes.size > 32) bytes.copyOfRange(bytes.size - 32, bytes.size)
                else ByteArray(32 - bytes.size) + bytes
            }
            return byteArrayOf(4) + coordinate(key.w.affineX) + coordinate(key.w.affineY)
        }
    }
}

class TransferSession(private val offer: TransferOffer) {
    private val socket = Socket()
    private val cryptoState = lazy { TransferCrypto(offer) }
    private val crypto
        get() = cryptoState.value

    private val json = Json {
        encodeDefaults = true
        explicitNulls = false
    }
    private var deadline: Long = 0

    fun connect(): String {
        deadline = System.nanoTime() + 180_000_000_000L
        socket.connect(InetSocketAddress(offer.address, offer.port), 10_000)
        socket.soTimeout = 180_000
        val hello =
            TransferHello(
                1,
                offer.id.joinToString("") { "%02x".format(it.toInt() and 255) },
                Base64.getUrlEncoder().withoutPadding().encodeToString(crypto.publicKey),
            )
        writeFrame(json.encodeToString(hello).toByteArray(), 4096)
        writeFrame(crypto.seal("hello", ByteArray(0)), TransferCrypto.MAX_FRAME)
        val confirmation =
            json.decodeFromString<TransferConfirmation>(
                decodeUtf8(crypto.open("confirm", readFrame(4096)))
            )
        require(confirmation.challenge.matches(Regex("[A-Za-z0-9_-]{43}"))) { "配对挑战格式无效" }
        return crypto.confirmationCode(Base64.getUrlDecoder().decode(confirmation.challenge))
    }

    fun receive(): TransferPayload {
        val plaintext = crypto.open("payload", readFrame())
        return try {
            json.decodeFromString<TransferPayload>(decodeUtf8(plaintext))
        } catch (failure: SerializationException) {
            throw IllegalArgumentException("传输数据格式无效，未导入任何记录。", failure)
        } catch (failure: java.nio.charset.CharacterCodingException) {
            throw IllegalArgumentException("传输数据不是有效的 UTF-8，未导入任何记录。", failure)
        } finally {
            plaintext.fill(0)
        }
    }

    fun receipt(status: String) {
        require(status == "imported" || status == "cancelled")
        writeFrame(
            crypto.seal("receipt", json.encodeToString(TransferReceipt(status)).toByteArray()),
            TransferCrypto.MAX_FRAME,
        )
    }

    private fun writeFrame(bytes: ByteArray, limit: Int) {
        require(bytes.size <= limit)
        DataOutputStream(socket.getOutputStream()).apply {
            writeInt(bytes.size)
            write(bytes)
            flush()
        }
    }

    private fun decodeUtf8(bytes: ByteArray): String =
        Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(bytes))
            .toString()

    private fun readFrame(limit: Int = TransferCrypto.MAX_FRAME): ByteArray {
        val input = socket.getInputStream()
        fun exact(length: Int): ByteArray {
            val bytes = ByteArray(length)
            var offset = 0
            while (offset < length) {
                val remaining = (deadline - System.nanoTime()) / 1_000_000
                if (remaining <= 0) throw java.net.SocketTimeoutException("配对已过期")
                socket.soTimeout = remaining.toInt().coerceAtLeast(1)
                val count = input.read(bytes, offset, length - offset)
                if (count < 0) throw java.io.EOFException("电脑已结束传输")
                offset += count
            }
            return bytes
        }
        val length = ByteBuffer.wrap(exact(4)).int
        require(length in 28..limit) { "传输帧大小无效" }
        return exact(length)
    }

    fun close() {
        socket.close()
        if (cryptoState.isInitialized()) cryptoState.value.close()
    }
}
