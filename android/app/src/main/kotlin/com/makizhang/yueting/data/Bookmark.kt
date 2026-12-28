package com.makizhang.yueting.data

import org.json.JSONObject
import com.makizhang.yueting.model.Track

/**
 * A saved listening position for one track.
 *
 * [note] is the user's own label ("这段是讲第三章"), kept short so the list row
 * stays one line; an empty note simply falls back to the album name.
 */
class Bookmark(
    val track: Track,
    val positionMs: Long,
    val createdAt: Long,
    val note: String = "",
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("track", JSONObject(track.toJson().filterValues { it != null }))
        put("position", positionMs)
        put("createdAt", createdAt)
        if (note.isNotEmpty()) put("note", note)
    }

    /** Copy with a new note, so the list can be edited without a new identity. */
    fun withNote(value: String): Bookmark = Bookmark(
        track = track,
        positionMs = positionMs,
        createdAt = createdAt,
        note = value.trim().take(MAX_NOTE_LENGTH),
    )

    companion object {
        /** Capped so a pasted paragraph cannot break the row layout. */
        const val MAX_NOTE_LENGTH = 80

        fun fromJson(value: JSONObject): Bookmark? {
            val raw = value.optJSONObject("track") ?: return null
            val map = raw.toMap()
            val id = (map["id"] ?: "").toString().substringAfter(':')
            if (id.isEmpty()) return null
            return Bookmark(
                track = Track(
                    rawId = id,
                    title = (map["title"] ?: "").toString(),
                    artist = (map["artist"] ?: "").toString(),
                    album = (map["album"] ?: "").toString(),
                    albumId = (map["album_id"] ?: "").toString(),
                    duration = (map["duration"] as? Number)?.toDouble() ?: 0.0,
                    coverUrl = (map["cover_url"] as? String)?.takeIf { it.isNotEmpty() },
                ),
                positionMs = value.optLong("position", 0L),
                createdAt = value.optLong("createdAt", 0L),
                note = value.optString("note").take(MAX_NOTE_LENGTH),
            )
        }

        private fun JSONObject.toMap(): Map<String, Any?> =
            keys().asSequence().associateWith { key -> if (isNull(key)) null else opt(key) }
    }
}