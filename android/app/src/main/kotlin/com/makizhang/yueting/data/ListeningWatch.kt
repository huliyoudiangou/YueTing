package com.makizhang.yueting.data

import com.makizhang.yueting.model.XmlyException

/**
 * One metered listening session.
 *
 * Only device playback state may advance [unsaved]: a position update proves
 * nothing, because a seek can move the position without a second of audio
 * having been heard. Elapsed wall time is multiplied by the playback speed and
 * accumulated once the player reports it is actually playing.
 */
internal class ListeningWatch(
    val identity: String,
    val trackId: String,
    var speed: Double,
    var sampledAt: Long,
) {
    var settledAt: Long = sampledAt
    var playing: Boolean = false
    var suspended: Boolean = false
    var unsaved: Double = 0.0

    fun captureElapsed(now: Long) {
        val elapsed = if (now > sampledAt) (now - sampledAt) / 1000.0 else 0.0
        if (playing) unsaved += elapsed * speed
        sampledAt = now
    }
}

/** Bounds shared by the ledger and the player, kept in one place. */
object UsageLimits {
    const val MIN_SPEED = 0.5
    const val MAX_SPEED = 3.0

    /** Deepest single report the protocol accepts, in seconds. */
    const val MAX_REPORT_SECONDS = 24 * 60 * 60

    /** A balance above this means the day is free and reporting would be refused. */
    const val FREE_DAY_SECONDS = 20 * 60 * 60

    fun requireSpeed(speed: Double) {
        if (!speed.isFinite() || speed < MIN_SPEED || speed > MAX_SPEED) {
            throw XmlyException("invalid_speed", "播放倍速范围为 0.5–3.0", definitive = true)
        }
    }
}