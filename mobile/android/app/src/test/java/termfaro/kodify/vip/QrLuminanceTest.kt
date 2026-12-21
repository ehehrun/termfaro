package termfaro.kodify.vip

import com.google.zxing.*
import com.google.zxing.common.HybridBinarizer
import java.io.File
import java.nio.ByteBuffer
import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Test

class QrLuminanceTest {
    @Test
    fun realQrDecodesWithCroppedPaddedStridedLumaAtEveryOrientation() {
        val text =
            Json.parseToJsonElement(
                    File(checkNotNull(System.getProperty("termfaro.transfer.vector"))).readText()
                )
                .jsonObject
                .getValue("qr")
                .jsonPrimitive
                .content
        val qr =
            com.google.zxing.qrcode.QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 360, 360)
        repeat(4) { rotation ->
            val rowStride = 370 * 2 + 9
            val bytes = ByteArray(rowStride * 370) { 127 }
            for (y in 0 until 360) for (x in 0 until 360) {
                val (sourceX, sourceY) =
                    when (rotation) {
                        0 -> x to y
                        1 -> y to 359 - x
                        2 -> 359 - x to 359 - y
                        else -> 359 - y to x
                    }
                bytes[(y + 5) * rowStride + (x + 5) * 2] =
                    if (qr[sourceX, sourceY]) 0 else 255.toByte()
            }
            val luma = qrLuminance(ByteBuffer.wrap(bytes), rowStride, 2, 5, 5, 360, 360)
            val decoded =
                MultiFormatReader()
                    .decode(
                        BinaryBitmap(
                            HybridBinarizer(
                                PlanarYUVLuminanceSource(luma, 360, 360, 0, 0, 360, 360, false)
                            )
                        )
                    )
            assertEquals(text, decoded.text)
        }
    }

    @Test
    fun contiguousLumaHonorsPositionAndLastRowWithoutPadding() {
        val bytes = byteArrayOf(99, 99, 1, 2, 77, 3, 4)
        val buffer = ByteBuffer.wrap(bytes).apply { position(2) }
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), qrLuminance(buffer, 3, 1, 0, 0, 2, 2))
        assertEquals(2, buffer.position())
    }
}
