package com.makizhang.yueting.data

import java.util.concurrent.ConcurrentHashMap
import org.json.JSONArray
import org.json.JSONObject
import com.makizhang.yueting.api.XmlyClient
import com.makizhang.yueting.model.Track
import com.makizhang.yueting.model.XMLY_ALBUM_PAGE_SIZE

/**
 * Keeps a subscribed album's new episodes coming down on their own.
 *
 * The catalogue at the moment consent is given becomes the baseline: it is
 * stored as `seen` and never backfilled, so turning the switch on downloads
 * only episodes published afterwards. Every scan reads the full catalogue and
 * enqueues only ids that are neither seen nor already a task, which makes a
 * repeated scan (or a restart) harmless.
 */
class AutoDownloadManager(
    private val storage: AppStorage,
    private val client: (String) -> XmlyClient,
    private val hasTask: (String) -> Boolean,
    private val enqueue: (List<Track>, String) -> Unit,
) {
    private val scanning = ConcurrentHashMap<String, Boolean>()

    private fun key(identity: String, albumId: String) = "$identity/$albumId"

    fun enabled(identity: String, albumId: String): Boolean =
        record(identity, albumId)?.optBoolean("enabled") == true

    /** Album ids with automatic download on for [identity]. */
    fun albums(identity: String): Set<String> {
        val all = storage.state().optJSONObject("settings")?.optJSONObject("autoDownloads")
            ?: return emptySet()
        val albums = all.optJSONObject(identity) ?: return emptySet()
        return albums.keys().asSequence()
            .filter { albums.optJSONObject(it)?.optBoolean("enabled") == true }
            .toSet()
    }

    /**
     * Turns automatic download on or off.
     *
     * Enabling reads the whole catalogue first: the switch is a promise about
     * future episodes, and the ones already published stay untouched.
     */
    fun setEnabled(identity: String, albumId: String, confirmed: Boolean) {
        if (!confirmed) {
            write(identity, albumId) { it.put("enabled", false) }
            return
        }
        val seen = catalogue(identity, albumId).map { it.id }
        write(identity, albumId) { record ->
            record.put("enabled", true)
            record.put("seen", JSONArray(seen))
        }
    }

    /** Scans every album that has automatic download on. */
    fun scanAll() {
        val identities = storage.state().optJSONObject("settings")
            ?.optJSONObject("autoDownloads")?.keys()?.asSequence()?.toList()
            ?: return
        for (identity in identities) {
            for (albumId in albums(identity)) scan(identity, albumId)
        }
    }

    /** Enqueues episodes published since the last scan. */
    fun scan(identity: String, albumId: String) {
        if (!enabled(identity, albumId)) return
        if (scanning.putIfAbsent(key(identity, albumId), true) != null) return
        try {
            val record = record(identity, albumId) ?: return
            val seen = record.optJSONArray("seen")?.let { array ->
                (0 until array.length()).mapNotNull { array.optString(it).takeIf(String::isNotEmpty) }.toSet()
            } ?: emptySet()
            val tracks = catalogue(identity, albumId)
            val fresh = tracks.filter { it.id !in seen && !hasTask(it.id) }
            if (fresh.isNotEmpty()) enqueue(fresh, identity)
            val merged = (seen + tracks.map { it.id }).toList()
            write(identity, albumId) { next -> next.put("seen", JSONArray(merged)) }
        } finally {
            scanning.remove(key(identity, albumId))
        }
    }

    /** Reads the complete catalogue, newest page last. */
    private fun catalogue(identity: String, albumId: String): List<Track> {
        val api = client(identity)
        val tracks = mutableListOf<Track>()
        var page = 1
        while (page <= MAX_PAGES) {
            val result = api.album(albumId, page = page)
            if (result.tracks.isEmpty()) break
            tracks += result.tracks
            if (result.tracks.size < XMLY_ALBUM_PAGE_SIZE || tracks.size >= result.total) break
            page++
        }
        return tracks.distinctBy { it.id }
    }

    private fun record(identity: String, albumId: String): JSONObject? =
        storage.state().optJSONObject("settings")
            ?.optJSONObject("autoDownloads")
            ?.optJSONObject(identity)
            ?.optJSONObject(albumId)

    private fun write(identity: String, albumId: String, change: (JSONObject) -> Unit) {
        storage.transaction { state ->
            val settings = state.optJSONObject("settings")
                ?: JSONObject().also { state.put("settings", it) }
            val all = settings.optJSONObject("autoDownloads")
                ?: JSONObject().also { settings.put("autoDownloads", it) }
            val albums = all.optJSONObject(identity)
                ?: JSONObject().also { all.put(identity, it) }
            val record = albums.optJSONObject(albumId)
                ?: JSONObject().also { albums.put(albumId, it) }
            change(record)
        }
    }

    private companion object {
        const val MAX_PAGES = 50
    }
}