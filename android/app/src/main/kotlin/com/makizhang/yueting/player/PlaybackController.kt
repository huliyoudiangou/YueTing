package com.makizhang.yueting.player

import android.content.ComponentName
import android.content.Context
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.makizhang.yueting.data.AppLog
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

data class PlaybackUi(
    val title: String? = null,
    val playing: Boolean = false,
    val positionMs: Long = 0,
    val durationMs: Long = 0,
) {
    val active: Boolean get() = title != null
}

/**
 * Thin client of [PlaybackService]. The service owns the player, so navigation,
 * backgrounding and process-level recreation never interrupt audio.
 */
class PlaybackController(private val context: Context) {
    private val _state = MutableStateFlow(PlaybackUi())
    val state: StateFlow<PlaybackUi> = _state.asStateFlow()

    /** A player failure with where playback was when it happened. */
    class Failure(val message: String, val positionMs: Long)

    /** Last player failure; surfaced to the UI instead of failing silently. */
    private val _error = MutableStateFlow<Failure?>(null)
    val error: StateFlow<Failure?> = _error.asStateFlow()

    /**
     * Emits the media id of the item that ran to its end.
     *
     * The id matters: swapping media items makes the player report ENDED for the
     * outgoing item, and advancing on that would skip the episode just chosen.
     */
    private val _ended = MutableSharedFlow<String?>(extraBufferCapacity = 4)
    val ended: SharedFlow<String?> = _ended.asSharedFlow()

    private var controller: MediaController? = null
    private var playbackStarted: (() -> Unit)? = null
    private val mainHandler = android.os.Handler(android.os.Looper.getMainLooper())

    /**
     * Resumes after a transient audio-focus loss that never sent a gain.
     *
     * Media3 pauses for `AUDIOFOCUS_LOSS_TRANSIENT` and waits for the system to
     * send the gain back. Some ROMs (MIUI among them) do not always deliver it,
     * leaving the player paused with focus still held, which looks exactly like
     * playback stopping by itself. A few seconds later, if nothing else is
     * playing, we resume; calls and other music apps are left alone.
     */
    private val resumeAfterFocusLoss = Runnable {
        val media = controller ?: return@Runnable
        if (media.isPlaying) return@Runnable
        if (media.playbackSuppressionReason !=
            Player.PLAYBACK_SUPPRESSION_REASON_TRANSIENT_AUDIO_FOCUS_LOSS
        ) {
            return@Runnable
        }
        val audio = context.getSystemService(android.media.AudioManager::class.java)
            ?: return@Runnable
        if (audio.mode == android.media.AudioManager.MODE_IN_CALL ||
            audio.mode == android.media.AudioManager.MODE_IN_COMMUNICATION
        ) {
            return@Runnable
        }
        if (audio.isMusicActive) return@Runnable
        AppLog.w("player", "transient audio focus loss was not regained; resuming playback")
        media.play()
    }
    private var pending: ((MediaController) -> Unit)? = null

    private val listener = object : Player.Listener {
        override fun onPlayerError(error: androidx.media3.common.PlaybackException) {
            val httpCode = error.cause?.let { cause ->
                (cause as? androidx.media3.datasource.HttpDataSource.InvalidResponseCodeException)?.responseCode
            }
            val where = (controller?.currentPosition ?: _state.value.positionMs).coerceAtLeast(0)
            com.makizhang.yueting.data.AppLog.w(
                "player",
                "player error media=${controller?.currentMediaItem?.mediaId} " +
                    "http=${httpCode ?: "-"} code=${error.errorCodeName} pos=$where",
            )
            _error.value = Failure(
                message = when {
                    httpCode != null -> "播放失败：服务端返回 HTTP $httpCode"
                    else -> "播放失败：${error.errorCodeName}"
                },
                positionMs = where,
            )
            _state.update { it.copy(playing = false) }
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            AppLog.i(
                "player",
                "state=${stateName(playbackState)} media=${controller?.currentMediaItem?.mediaId}",
            )
            if (playbackState == Player.STATE_ENDED) {
                _ended.tryEmit(controller?.currentMediaItem?.mediaId)
            }
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            AppLog.i(
                "player",
                "playWhenReady=$playWhenReady reason=${whenReadyReason(reason)} " +
                    "media=${controller?.currentMediaItem?.mediaId}",
            )
            mainHandler.removeCallbacks(resumeAfterFocusLoss)
            if (!playWhenReady && reason == Player.PLAY_WHEN_READY_CHANGE_REASON_AUDIO_FOCUS_LOSS) {
                mainHandler.postDelayed(resumeAfterFocusLoss, FOCUS_RESUME_DELAY_MS)
            }
        }

        override fun onPlaybackSuppressionReasonChanged(playbackSuppressionReason: Int) {
            AppLog.i(
                "player",
                "suppression=${suppressionName(playbackSuppressionReason)} " +
                    "media=${controller?.currentMediaItem?.mediaId}",
            )
        }

        override fun onEvents(player: Player, events: Player.Events) {
            val duration = player.duration.takeIf { it != C.TIME_UNSET && it > 0 } ?: 0
            _state.update {
                it.copy(
                    playing = player.isPlaying,
                    positionMs = player.currentPosition.coerceAtLeast(0),
                    durationMs = duration,
                )
            }
        }
    }

    /** Connects once; safe to call from every Activity start. */
    fun connect() {
        val existing = controller
        if (existing != null && existing.isConnected) return
        if (existing != null) {
            existing.removeListener(listener)
            runCatching { existing.release() }
            controller = null
        }
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val future = MediaController.Builder(context, token)
            .setListener(
                object : MediaController.Listener {
                    override fun onDisconnected(controller: MediaController) {
                        AppLog.w("player", "controller disconnected from playback service")
                    }
                },
            )
            .buildAsync()
        future.addListener({
            val mediaController = runCatching { future.get() }.getOrNull() ?: return@addListener
            controller = mediaController
            mediaController.addListener(listener)
            pending?.let {
                pending = null
                it(mediaController)
            }
        }, context.mainExecutor)
    }

    fun release() {
        mainHandler.removeCallbacks(resumeAfterFocusLoss)
        controller?.removeListener(listener)
        controller?.release()
        controller = null
    }

    /**
     * [startPositionMs] is applied while the item is queued. Seeking right
     * after prepare() is dropped by ExoPlayer because the player is still
     * buffering, which left the intro trim silently ignored.
     */
    fun start(
        url: String,
        title: String,
        artist: String = "",
        artworkUrl: String? = null,
        mediaId: String = "",
        durationMs: Long = 0,
        startPositionMs: Long = 0,
        cacheKey: String? = null,
        onStarted: () -> Unit,
    ) {
        playbackStarted = onStarted
        withController { media ->
            _error.value = null
            media.setMediaItem(
                mediaItemFor(
                    url = url,
                    mediaId = mediaId.ifBlank { title },
                    title = title,
                    artist = artist,
                    artworkUrl = artworkUrl,
                    durationMs = durationMs,
                    cacheKey = cacheKey,
                ),
                startPositionMs.coerceAtLeast(0),
            )
            media.prepare()
            media.play()
            _state.update {
                it.copy(
                    title = title,
                    playing = true,
                    positionMs = startPositionMs.coerceAtLeast(0),
                    durationMs = 0,
                )
            }
            playbackStarted?.invoke()
            playbackStarted = null
        }
    }

    /**
     * Play/pause from the UI or the notification.
     *
     * A finished item has to be rewound first: ExoPlayer ignores plain play()
     * at STATE_ENDED, which made the button look broken right after an episode
     * ran out.
     */
    /** False until the service is told to load something. */
    fun hasMedia(): Boolean = (controller?.mediaItemCount ?: 0) > 0

    fun toggle() = withController { media ->
        if (media.isPlaying) {
            media.pause()
        } else {
            if (media.playbackState == Player.STATE_ENDED) media.seekTo(0)
            media.play()
        }
    }

    /** Stops audio without clearing the item, e.g. when the quota runs out. */
    fun pause() = withController { if (it.isPlaying) it.pause() }

    fun currentPosition(): Long = controller?.currentPosition ?: _state.value.positionMs

    fun seekTo(positionMs: Long) = withController { it.seekTo(positionMs) }

    fun skipBy(deltaMs: Long) = withController { media ->
        val target = (media.currentPosition + deltaMs).coerceIn(0, maxOf(media.duration, 0))
        media.seekTo(target)
    }

    fun setSpeed(speed: Float) = withController { it.setPlaybackSpeed(speed) }

    /** App-level volume, independent of the device stream volume. */
    fun setVolume(volume: Float) = withController { it.volume = volume.coerceIn(0f, 1f) }

    fun stop() = withController {
        mainHandler.removeCallbacks(resumeAfterFocusLoss)
        it.stop()
        it.clearMediaItems()
        _state.update { PlaybackUi() }
    }

    private inline fun withController(crossinline action: (MediaController) -> Unit) {
        val existing = controller
        if (existing != null && existing.isConnected) {
            action(existing)
            return
        }
        pending = { action(it) }
        connect()
    }

    /** Names for the player state, so the log says "READY" instead of 3. */
    private fun stateName(state: Int): String = when (state) {
        Player.STATE_IDLE -> "IDLE"
        Player.STATE_BUFFERING -> "BUFFERING"
        Player.STATE_READY -> "READY"
        Player.STATE_ENDED -> "ENDED"
        else -> state.toString()
    }

    /**
     * Why `playWhenReady` changed.
     *
     * This is the one that matters when a stream stops by itself: an audio
     * focus loss (2/3) or a user request (1) look identical in the UI, and the
     * log has to tell them apart.
     */
    private fun whenReadyReason(reason: Int): String = when (reason) {
        Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST -> "user"
        Player.PLAY_WHEN_READY_CHANGE_REASON_AUDIO_FOCUS_LOSS -> "audio-focus-loss"
        Player.PLAY_WHEN_READY_CHANGE_REASON_AUDIO_BECOMING_NOISY -> "becoming-noisy"
        Player.PLAY_WHEN_READY_CHANGE_REASON_REMOTE -> "remote"
        Player.PLAY_WHEN_READY_CHANGE_REASON_END_OF_MEDIA_ITEM -> "end-of-media-item"
        Player.PLAY_WHEN_READY_CHANGE_REASON_SUPPRESSED_TOO_LONG -> "suppressed-too-long"
        else -> reason.toString()
    }

    private fun suppressionName(reason: Int): String = when (reason) {
        Player.PLAYBACK_SUPPRESSION_REASON_NONE -> "none"
        Player.PLAYBACK_SUPPRESSION_REASON_TRANSIENT_AUDIO_FOCUS_LOSS -> "audio-focus-loss"
        Player.PLAYBACK_SUPPRESSION_REASON_UNSUITABLE_AUDIO_ROUTE -> "unsuitable-route"
        Player.PLAYBACK_SUPPRESSION_REASON_UNSUITABLE_AUDIO_OUTPUT -> "unsuitable-output"
        else -> reason.toString()
    }

    private companion object {
        /** Long enough for a notification sound or a short prompt to finish. */
        const val FOCUS_RESUME_DELAY_MS = 3_000L
    }
}
