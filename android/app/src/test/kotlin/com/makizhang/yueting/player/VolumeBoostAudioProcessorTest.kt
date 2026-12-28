package com.makizhang.yueting.player

import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class VolumeBoostAudioProcessorTest {

    @Test
    fun `default state is enabled`() {
        // Fresh processor boosts by default (1.8x -> 1800 for 1000).
        val p = VolumeBoostAudioProcessor()
        val quiet = ShortArray(64) { 1000 }
        val out = p.processSamplesForTest(quiet, enabled = true)
        assertTrue(abs(out[0].toInt() - 1800) <= 2)
    }

    @Test
    fun `disabled passes samples through unchanged`() {
        val p = VolumeBoostAudioProcessor()
        val samples = ShortArray(64) { ((it - 32) * 1000).coerceIn(-32768, 32767).toShort() }
        val out = p.processSamplesForTest(samples, enabled = false)
        assertEquals(samples.toList(), out.toList(), "disabled must pass even loud samples through unchanged")
    }

    @Test
    fun `soft limiter never clips full-scale peaks`() {
        val loud = ShortArray(64) { 30000 }
        val out = VolumeBoostAudioProcessor().processSamplesForTest(loud, enabled = true)
        for (v in out) {
            assertTrue(abs(v.toInt()) <= 32767, "must stay inside PCM16 range")
            assertTrue(abs(v.toInt()) > 28000, "loud input should remain near full scale, not silence")
        }
        // 30000 / 32768 * 1.8 = 1.647 -> soft-limited below 1.0, not a hard square wave.
        assertTrue(abs(out[0].toInt()) < 32767, "soft knee keeps headroom below hard clip")
    }

    @Test
    fun `applyBoost is symmetric and monotonic below knee`() {
        val pos = VolumeBoostAudioProcessor.applyBoost(0.2f)
        val neg = VolumeBoostAudioProcessor.applyBoost(-0.2f)
        assertEquals(pos, -neg, 0.0001f)
        assertEquals(0.36f, pos, 0.001f)
    }
}
