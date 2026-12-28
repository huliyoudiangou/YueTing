package com.makizhang.yueting.data

import org.json.JSONObject
import com.makizhang.yueting.api.XmlyClient
import com.makizhang.yueting.api.XmlyHistory
import com.makizhang.yueting.model.HistoryRecord
import com.makizhang.yueting.model.Track

/**
 * Durable queue for cloud listening progress.
 *
 * The merge endpoint is a write, so a timeout leaves the outcome unknown and
 * the report is never replayed blindly. Every progress snapshot is therefore
 * written to disk first and removed only after the service confirms a sync
 * point; a failed upload stays queued and is retried with backoff. The history
 * page also merges the queue into the cloud list, so an episode played just now
 * is visible even while the upload is still pending.
 *
 * One entry per album is kept: only the newest position of a book matters, and
 * the queue is bounded so a long session cannot grow the state file forever.
 */
class HistorySync(
    private val storage: AppStorage,
    private val clientFor: (String) -> XmlyClient,
) {
    /** Stores the newest progress snapshot for [track]'s album. */
    fun record(
        identity: String,
        track: Track,
        positionSeconds: Double,
        startedAtMs: Long,
        endedAtMs: Long,
    ) {
        val album = track.albumKey.ifEmpty { return }
        if (!track.id.startsWith("xmly:")) return
        if (!positionSeconds.isFinite() || positionSeconds < 0) return
        if (startedAtMs <= 0 || startedAtMs > endedAtMs) return
        val entry = JSONObject().apply {
            put("track", PlaySession.trackToJson(track))
            put("position", positionSeconds)
            put("startedAt", startedAtMs)
            put("endedAt", endedAtMs)
        }
        storage.transaction { state ->
            val library = state.optJSONObject("library")
                ?: JSONObject().also { state.put("library", it) }
            val account = library.optJSONObject(identity)
                ?: JSONObject().also { library.put(identity, it) }
            val pending = account.optJSONObject(PENDING_KEY)
                ?: JSONObject().also { account.put(PENDING_KEY, it) }
            pending.put(album, entry)
            if (pending.length() > MAX_PENDING) {
                val oldest = pending.keys().asSequence()
                    .sortedBy { pending.optJSONObject(it)?.optLong("endedAt") ?: 0L }
                    .take(pending.length() - MAX_PENDING)
                    .toList()
                oldest.forEach { pending.remove(it) }
            }
        }
    }

    /** Queued snapshots, newest first, shaped like cloud history rows. */
    fun pending(identity: String): List<HistoryRecord> {
        val node = pendingNode(identity) ?: return emptyList()
        val records = mutableListOf<HistoryRecord>()
        val keys = node.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            val entry = node.optJSONObject(key) ?: continue
            val track = PlaySession.trackFromJson(entry.optJSONObject("track") ?: continue) ?: continue
            records += HistoryRecord(
                track = track,
                positionSeconds = entry.optDouble("position", 0.0),
                updatedAt = entry.optLong("endedAt", 0L),
            )
        }
        return records.sortedByDescending { it.updatedAt }
    }

    /** Number of snapshots still waiting to be uploaded. */
    fun pendingCount(identity: String): Int = pendingNode(identity)?.length() ?: 0

    /**
     * Uploads queued snapshots; returns how many are still queued.
     *
     * A snapshot the service rejects outright (invalid data) would block the
     * queue forever, so validation errors are dropped; transport and server
     * failures stay and are retried later.
     */
    fun flush(identity: String): Int {
        val node = pendingNode(identity) ?: return 0
        if (node.length() == 0) return 0
        val history = XmlyHistory(clientFor(identity))
        val keys = node.keys().asSequence().toList()
        for (key in keys) {
            val entry = node.optJSONObject(key) ?: continue
            val track = PlaySession.trackFromJson(entry.optJSONObject("track") ?: continue) ?: continue
            val result = runCatching {
                history.sync(
                    track = track,
                    positionSeconds = entry.optDouble("position", 0.0),
                    startedAtMs = entry.optLong("startedAt", 0L),
                    endedAtMs = entry.optLong("endedAt", 0L),
                )
            }
            result.onSuccess { removeIfUnchanged(identity, key, entry) }
            result.onFailure { error ->
                if (error is com.makizhang.yueting.model.XmlyException &&
                    error.code in DROP_ON_ERROR
                ) {
                    removeIfUnchanged(identity, key, entry)
                }
            }
        }
        return pendingCount(identity)
    }

    /**
     * Removes [key] only when the stored snapshot is still the exact one just
     * uploaded. A newer position recorded while the HTTP request was in flight
     * must never be deleted along with an older upload.
     */
    private fun removeIfUnchanged(identity: String, key: String, uploadedEntry: JSONObject) {
        val uploadedText = uploadedEntry.toString()
        storage.transaction { state ->
            val pending = state.optJSONObject("library")
                ?.optJSONObject(identity)
                ?.optJSONObject(PENDING_KEY)
            val current = pending?.optJSONObject(key)
            if (current != null && current.toString() == uploadedText) {
                pending.remove(key)
            }
        }
    }

    private fun pendingNode(identity: String): JSONObject? =
        storage.state().optJSONObject("library")
            ?.optJSONObject(identity)
            ?.optJSONObject(PENDING_KEY)

    private companion object {
        const val PENDING_KEY = "pendingHistory"
        const val MAX_PENDING = 256

        /**
         * A record the service can never accept must not block the rest.
         * Unknown outcomes stay queued: the merge is keyed by album/track, so
         * re-sending the same snapshot updates the same row instead of adding
         * a second one.
         */
        val DROP_ON_ERROR = setOf("invalid_history")
    }
}