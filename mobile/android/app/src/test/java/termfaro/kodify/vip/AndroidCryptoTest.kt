package termfaro.kodify.vip

import com.jcraft.jsch.Buffer
import com.jcraft.jsch.SignatureEdDSA
import com.jcraft.jsch.bc.SignatureEd25519
import java.security.SecureRandom
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.junit.Assert.*
import org.junit.Test

class AndroidCryptoTest {
    @Test
    fun androidBaseJavaBouncyCastleEd25519SignsAndRejectsModifiedBytes() {
        val privateKey = Ed25519PrivateKeyParameters(SecureRandom())
        val message = "Termfaro pinned Android BC path".toByteArray()
        val signer: SignatureEdDSA = SignatureEd25519()
        signer.init()
        signer.setPrvKey(privateKey.encoded)
        signer.update(message)
        val signature = signer.sign()
        val algorithm = "ssh-ed25519".toByteArray()
        val wireSignature = ByteArray(8 + algorithm.size + signature.size)
        Buffer(wireSignature).apply {
            putString(algorithm)
            putString(signature)
        }
        val verifier: SignatureEdDSA = SignatureEd25519()
        verifier.init()
        verifier.setPubKey(privateKey.generatePublicKey().encoded)
        verifier.update(message)
        assertTrue(verifier.verify(wireSignature))
        val changed = message.copyOf()
        changed[0] = (changed[0].toInt() xor 1).toByte()
        verifier.update(changed)
        assertFalse(verifier.verify(wireSignature))
    }
}
