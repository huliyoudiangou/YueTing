package com.makizhang.yueting.player

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs
import kotlin.math.tanh

/**
 * Shared bridge for the volume-boost stage in Media3's AudioSink.
 * Default is enabled; toggling takes effect immediately without rebuilding the player.
 */
object VolumeBoostBus {
    private val processorInstance = VolumeBoostAudioProcessor()

    val processor: VolumeBoostAudioProcessor get() = processorInstance

    @Volatile
    private var enabled: Boolean = true

    fun publish(value: Boolean) {
        enabled = value
        processorInstance.setEnabled(value)
    }

    fun isEnabled(): Boolean = enabled
}

/**
 * Simple loudness booster (~+5dB linear pre-gain) with a smooth tanh soft limiter.
 *
 * Quiet dialogue is amplified by [GAIN] (1.8x); peaks approaching full scale are
 * compressed smoothly above [KNEE] instead of hard-clipping (no crackle/distortion).
 * Switching on/off glides the gain over a few milliseconds to avoid click artifacts,
 * and once settled at 1.0 the audio passes through bit-identically.
 */
class VolumeBoostAudioProcessor : BaseAudioProcessor() {

    @Volatile
    private var desiredEnabled: Boolean = true

    private var currentGain: Float = DEFAULT_BOOST_GAIN
    private var initialized: Boolean = false
    private var inputEncoding: Int = C.ENCODING_PCM_16BIT

    fun setEnabled(enabled: Boolean) {
        desiredEnabled = enabled
    }

    override fun onConfigure(inputAudioFormat: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat {
        inputEncoding = inputAudioFormat.encoding
        return when (inputAudioFormat.encoding) {
            C.ENCODING_PCM_16BIT, C.ENCODING_PCM_FLOAT -> inputAudioFormat
            else -> AudioProcessor.AudioFormat.NOT_SET
        }
    }

    override fun onFlush() {
        initialized = false
    }

    override fun onReset() {
        initialized = false
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val remaining = inputBuffer.remaining()
        if (remaining == 0) return
        val target = if (desiredEnabled) DEFAULT_BOOST_GAIN else 1f
        if (!initialized) {
            currentGain = target
            initialized = true
        }
        val out = replaceOutputBuffer(remaining)
        out.order(ByteOrder.LITTLE_ENDIAN)

        if (inputBuffer.order() == ByteOrder.BIG_ENDIAN) {
            inputBuffer.order(ByteOrder.LITTLE_ENDIAN)
        }

        if (inputEncoding == C.ENCODING_PCM_FLOAT) {
            while (inputBuffer.remaining() >= 4) {
                val sample = inputBuffer.getFloat()
                val g = glideGain(currentGain, target)
                currentGain = g
                if (target == 1f && abs(g - 1f) < 0.0004f) {
                    out.putFloat(sample)
                } else {
                    out.putFloat(applyBoost(sample, g).coerceIn(-1f, 1f))
                }
            }
        } else {
            while (inputBuffer.remaining() >= 2) {
                val sample = inputBuffer.getShort()
                val g = glideGain(currentGain, target)
                currentGain = g
                if (target == 1f && abs(g - 1f) < 0.0004f) {
                    out.putShort(sample)
                } else {
                    val y = applyBoost(sample.toFloat() / 32768f, g)
                    out.putShort((y * 32767f).toInt().coerceIn(-32768, 32767).toShort())
                }
            }
        }
        out.flip()
    }

    private fun glideGain(current: Float, target: Float): Float {
        if (abs(target - current) < 0.0004f) return target
        return current + (target - current) * 0.002f
    }

    internal fun processSamplesForTest(
        samples: ShortArray,
        enabled: Boolean = true,
    ): ShortArray {
        setEnabled(enabled)
        val input = ByteBuffer.allocate(samples.size * 2).order(ByteOrder.LITTLE_ENDIAN)
        for (s in samples) input.putShort(s)
        input.flip()
        onConfigure(
            AudioProcessor.AudioFormat(
                44100,
                2,
                C.ENCODING_PCM_16BIT,
            )
        )
        flush()
        queueInput(input)
        val result = ShortArray(samples.size)
        val output = output
        for (i in result.indices) result[i] = output.getShort()
        return result
    }

    companion object {
        /** ~+5.1 dB pre-gain: noticeably louder spoken word without harshness. */
        const val DEFAULT_BOOST_GAIN: Float = 1.8f
        private const val KNEE: Float = 0.82f

        /**
         * Applies [gain] to a normalized sample, then soft-clips peaks above [KNEE]
         * into (-1, 1) with a tanh curve so loud passages never hard-clip.
         */
        fun applyBoost(normalizedSample: Float, gain: Float = DEFAULT_BOOST_GAIN): Float {
            val scaled = normalizedSample * gain
            if (abs(scaled) <= KNEE) return scaled.coerceIn(-1f, 1f)
            val headroom = 1f - KNEE
            val excess = (abs(scaled) - KNEE) / headroom
            val compressed = KNEE + headroom * tanh(excess.toDouble()).toFloat()
            return if (scaled >= 0f) compressed else -compressed
        }
    }
}
