package termfaro.kodify.vip

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.progressSemantics
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

@Composable
internal fun LighthouseSpinner() {
    val transition = rememberInfiniteTransition(label = "Lighthouse spinner")
    val angle = transition.animateFloat(
        initialValue = 0f,
        targetValue = (2 * PI).toFloat(),
        animationSpec = infiniteRepeatable(tween(1800, easing = LinearEasing)),
        label = "Light beam angle",
    )
    Spacer(
        Modifier.size(32.dp).progressSemantics().drawWithCache {
            val tower = Path().apply {
                moveTo(13f, 15f)
                lineTo(19f, 15f)
                lineTo(21f, 25f)
                lineTo(11f, 25f)
                close()
            }
            val stripe = Path().apply {
                moveTo(12.2f, 19f)
                lineTo(19.8f, 19f)
                lineTo(20.4f, 22f)
                lineTo(11.6f, 22f)
                close()
            }
            val roof = Path().apply {
                moveTo(10.5f, 11f)
                lineTo(16f, 6f)
                lineTo(21.5f, 11f)
                close()
            }
            val lamp = Offset(16f, 13f)
            val beam = Path().apply {
                moveTo(lamp.x, lamp.y)
                lineTo(27f, 9.5f)
                lineTo(27f, 16.5f)
                close()
            }
            val tile = Color(0xFF17273D)
            val cream = Color(0xFFFFF2DC)
            val red = Color(0xFFF5654C)
            val base = Color(0xFFD8E5F0)
            val light = Color(0xFFFFE2A4)
            onDrawBehind {
                val radians = angle.value
                val horizontalScale = cos(radians)
                val depth = sin(radians)
                val front = depth.coerceAtLeast(0f)
                val rear = (-depth).coerceAtLeast(0f)
                scale(size.width / 32f, pivot = Offset.Zero) {
                    drawRoundRect(tile, Offset(1f, 1f), Size(30f, 30f), CornerRadius(7f))
                    scale(horizontalScale, 1f, pivot = lamp) {
                        drawPath(beam, light, alpha = .74f - .38f * rear)
                    }
                    drawPath(tower, cream)
                    drawPath(stripe, red)
                    drawRoundRect(cream, Offset(12f, 10f), Size(8f, 6f), CornerRadius(1.2f))
                    drawRect(tile, Offset(13f, 11.5f), Size(6f, 3f))
                    drawPath(roof, red)
                    drawLine(base, Offset(10f, 25f), Offset(22f, 25f), 2f, StrokeCap.Round)
                    scale(horizontalScale, 1f, pivot = lamp) {
                        drawPath(beam, light, alpha = .92f * front)
                    }
                    drawCircle(light, radius = 2.7f, center = lamp, alpha = .62f * front)
                    drawCircle(cream, radius = 1.35f, center = lamp)
                }
            }
        },
    )
}
