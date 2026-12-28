package com.makizhang.yueting.ui

import android.os.Build
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlurEffect
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/**
 * Shared geometry for the floating glass chrome (mini player and bottom dock).
 *
 * Both bars use the same margin, width and corner radius so they read as one
 * continuous dock instead of two unrelated pills.
 */
internal val FloatingChromeShape = RoundedCornerShape(24.dp)
internal val FloatingChromeMargin = 16.dp

/** How far the page behind a floating bar is blurred. */
internal val GlassBlurRadius = 60.dp

/** True when the current surface is a dark one (dark theme or OLED black). */
@Composable
internal fun isDarkSurface(): Boolean =
    MaterialTheme.colorScheme.surface.luminance() < 0.25f

/**
 * Translucent frosted-glass fill for floating chrome and cards.
 *
 * The alpha stays low so the page behind the bar keeps showing through; the
 * blur applied on top of it is what carries the frosted look, not opacity.
 */
@Composable
internal fun glassFillBrush(
    dark: Boolean = isDarkSurface(),
    strong: Boolean = true,
    /** True for the floating bars: a tinted wash instead of a white one. */
    tinted: Boolean = false,
): Brush {
    val scheme = MaterialTheme.colorScheme
    return if (dark) {
        val top = if (strong) 0.52f else 0.44f
        val bottom = if (strong) 0.42f else 0.34f
        Brush.verticalGradient(
            listOf(
                scheme.surfaceContainerHigh.copy(alpha = top),
                scheme.surfaceContainerLow.copy(alpha = bottom),
            ),
        )
    } else if (tinted) {
        // A tinted, mostly opaque fill: a white wash made the panel
        // indistinguishable from a blank page, and the gaps between the rows of
        // text inside the bar read as white strips. The tint keeps the panel
        // uniform while the blur still carries the frosted look.
        val alpha = if (strong) 0.96f else 0.90f
        Brush.verticalGradient(
            listOf(
                scheme.surfaceContainerHigh.copy(alpha = alpha),
                scheme.surfaceContainerHigh.copy(alpha = alpha),
            ),
        )
    } else {
        val top = if (strong) 0.58f else 0.50f
        val bottom = if (strong) 0.46f else 0.40f
        Brush.verticalGradient(
            listOf(
                Color.White.copy(alpha = top),
                scheme.surfaceContainerLow.copy(alpha = bottom),
            ),
        )
    }
}

/**
 * Optional inner highlight for glass panels.
 *
 * Deliberately faint: a 1 dp opaque border used to draw a bright white line
 * across the top of every floating bar, which read as a stray divider rather
 * than a glass edge. The highlight is a short gradient that fades out instead.
 */
@Composable
internal fun glassRimBrush(dark: Boolean = isDarkSurface()): Brush =
    if (dark) {
        Brush.verticalGradient(
            0f to Color.White.copy(alpha = 0.10f),
            0.5f to Color.Transparent,
        )
    } else {
        Brush.verticalGradient(
            0f to Color.White.copy(alpha = 0.30f),
            0.5f to Color.Transparent,
        )
    }

/**
 * Records everything this node draws into [layer] and still draws it normally.
 *
 * Apply to the page content, then hand the same layer to the floating bars:
 * they copy and blur the part of it that sits underneath themselves, which is
 * what turns a translucent bar into a real frosted-glass panel.
 */
internal fun Modifier.glassBackdropSource(layer: GraphicsLayer): Modifier = drawWithContent {
    layer.record(size = IntSize(size.width.roundToInt(), size.height.roundToInt())) {
        this@drawWithContent.drawContent()
    }
    drawLayer(layer)
}

/**
 * Frosted glass panel showing [backdrop] through a blur.
 *
 * Only the bar-sized slice of the backdrop is copied into the scratch layer, so
 * the cost is bounded by the bar rather than the whole screen. Below Android 12
 * there is no render-effect blur available, and the translucent fill is used on
 * its own, which still reads as glass.
 */
@Composable
internal fun Modifier.frostedGlass(
    backdrop: GraphicsLayer?,
    blurRadius: Dp = GlassBlurRadius,
): Modifier {
    val slice = rememberGraphicsLayer()
    var origin by remember { mutableStateOf(Offset.Zero) }
    val blurPx = with(LocalDensity.current) { blurRadius.toPx() }
    val canBlur = backdrop != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
    val fill = glassFillBrush(tinted = true)
    return this
        .onGloballyPositioned { coordinates -> origin = coordinates.positionInRoot() }
        .drawWithContent {
            val source = backdrop
            if (canBlur && source != null) {
                slice.record(size = IntSize(size.width.roundToInt(), size.height.roundToInt())) {
                    withTransform({ translate(-origin.x, -origin.y) }) { drawLayer(source) }
                }
                // Set on the layer that is about to be drawn: assigning it in a
                // SideEffect did not take effect before the first recorded frame.
                slice.renderEffect = BlurEffect(blurPx, blurPx)
                drawLayer(slice)
            }
            drawRect(brush = fill)
            drawContent()
        }
}