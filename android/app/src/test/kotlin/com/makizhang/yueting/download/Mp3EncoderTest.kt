package com.makizhang.yueting.download

import java.io.ByteArrayOutputStream
import kotlin.math.PI
import kotlin.math.sin
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class Mp3EncoderTest {
    private fun sine(seconds: Int, sampleRate: Int, channels: Int): ByteArray {
        val frames = seconds * sampleRate
        val out = ByteArrayOutputStream()
        for (i in 0 until frames) {
            val value = (sin(2 * PI * 440.0 * i / sampleRate) * 12000).toInt()
            for (c in 0 until channels) {
                out.write(value and 0xFF)
                out.write((value shr 8) and 0xFF)
            }
        }
        return out.toByteArray()
    }

    private fun encode(pcm: ByteArray, channels: Int, bitrate: Int, tags: Boolean = true): ByteArray {
        val output = ByteArrayOutputStream()
        Mp3Encoder(sampleRate = 44100, channels = channels, bitrateKbps = bitrate).use { encoder ->
            if (tags) encoder.setTags("第一章", "主播", "测试专辑", "3", null)
            encoder.start(output)
            var offset = 0
            val block = 4096 * channels * 2
            while (offset < pcm.size) {
                val length = minOf(block, pcm.size - offset)
                encoder.encode(pcm.copyOfRange(offset, offset + length), length, output)
                offset += length
            }
            encoder.finish(output)
        }
        return output.toByteArray()
    }

    @Test
    fun `encodes mono audio into an id3 tagged mp3`() {
        val mp3 = encode(sine(1, 44100, 1), channels = 1, bitrate = 64)
        // ID3v2 header, then a valid MPEG audio frame sync.
        assertEquals('I'.code.toByte(), mp3[0])
        assertEquals('D'.code.toByte(), mp3[1])
        assertEquals('3'.code.toByte(), mp3[2])
        val tagSize = ((mp3[6].toInt() and 0x7F) shl 21) or
            ((mp3[7].toInt() and 0x7F) shl 14) or
            ((mp3[8].toInt() and 0x7F) shl 7) or
            (mp3[9].toInt() and 0x7F)
        val frame = 10 + tagSize
        assertTrue(mp3.size > frame, "tag plus audio frames")
        assertEquals(0xFF, mp3[frame].toInt() and 0xFF, "frame sync first byte")
        assertEquals(0xE0, mp3[frame + 1].toInt() and 0xE0, "frame sync second byte")
        // One second at 64 kbit is about 8 KiB; the encoder adds padding and tags.
        assertTrue(mp3.size in 6_000..16_000, "unexpected size ${mp3.size}")
    }

    @Test
    fun `encodes stereo audio and rejects unsupported parameters`() {
        val mp3 = encode(sine(1, 44100, 2), channels = 2, bitrate = 128, tags = false)
        // No tag requested: the first bytes are the frame sync itself.
        assertEquals(0xFF, mp3[0].toInt() and 0xFF)
        assertTrue(mp3.size > 10_000, "stereo at 128 kbit is larger than mono at 64")

        for (bad in listOf(0, 3)) {
            val failure = runCatching { Mp3Encoder(44100, bad, 64) }.exceptionOrNull()
            assertTrue(failure is IllegalArgumentException, "channels $bad")
        }
        assertTrue(runCatching { Mp3Encoder(44100, 1, 320) }.isFailure, "bitrate outside the offered set")
    }
}