package com.makizhang.yueting.player

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.SonicAudioProcessor
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.sin
import kotlin.test.Test
import kotlin.test.assertTrue

/**
 * The player's speed control relies on Media3's Sonic time-stretcher. These
 * checks pin down that speeding up keeps the pitch: a 440 Hz tone must still be
 * 440 Hz, otherwise speech turns into a chipmunk.
 */
class SonicSpeedTest {
    private val sampleRate = 44100

    private fun stereoPcm(seconds: Double, hz: Double = 440.0): ByteArray {
        val frames = (seconds * sampleRate).toInt()
        val buffer = ByteBuffer.allocateDirect(frames * 4).order(ByteOrder.nativeOrder())
        for (i in 0 until frames) {
            val value = (sin(2 * PI * hz * i / sampleRate) * 12000).toInt()
            buffer.putShort(value.toShort())
            buffer.putShort(value.toShort())
        }
        buffer.flip()
        val bytes = ByteArray(buffer.remaining())
        buffer.get(bytes)
        return bytes
    }

    private fun process(speed: Float, input: ByteArray): ByteArray {
        val sonic = SonicAudioProcessor()
        sonic.setSpeed(speed)
        sonic.setPitch(1f)
        sonic.configure(AudioProcessor.AudioFormat(sampleRate, 2, C.ENCODING_PCM_16BIT))
        sonic.flush()
        val buffer = ByteBuffer.allocateDirect(input.size).order(ByteOrder.nativeOrder())
        buffer.put(input)
        buffer.flip()
        sonic.queueInput(buffer)
        sonic.queueEndOfStream()
        val output = ByteArrayOutputStream()
        while (true) {
            val chunk = sonic.getOutput()
            if (chunk.remaining() > 0) {
                val bytes = ByteArray(chunk.remaining())
                chunk.get(bytes)
                output.write(bytes)
            }
            if (sonic.isEnded()) break
            if (chunk === AudioProcessor.EMPTY_BUFFER && !sonic.isActive()) break
        }
        return output.toByteArray()
    }

    /** Zero-crossing estimate of the dominant frequency of one channel. */
    private fun frequency(pcm: ByteArray): Double {
        val buffer = ByteBuffer.wrap(pcm).order(ByteOrder.LITTLE_ENDIAN)
        val samples = pcm.size / 4
        var crossings = 0
        var previous = 0
        var started = false
        for (i in 0 until samples) {
            buffer.getShort()
            val value = buffer.getShort().toInt()
            if (!started) {
                previous = value
                started = true
                continue
            }
            if ((previous < 0 && value >= 0) || (previous >= 0 && value < 0)) crossings++
            previous = value
        }
        val seconds = samples / sampleRate.toDouble()
        return crossings / 2.0 / seconds
    }

    @Test
    fun `speeding up keeps the tone at its original pitch`() {
        val input = stereoPcm(1.0)
        for (speed in listOf(1.25f, 1.5f, 2.0f)) {
            val output = process(speed, input)
            val hz = frequency(output)
            assertTrue(abs(hz - 440.0) < 25.0, "speed $speed changed the pitch to $hz Hz")
            // The stretched stream is shorter by roughly the speed factor.
            val ratio = output.size.toDouble() / input.size
            assertTrue(ratio < 1.0, "speed $speed did not shorten the stream ($ratio)")
        }
    }
}