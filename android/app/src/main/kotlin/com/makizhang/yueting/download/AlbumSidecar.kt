package com.makizhang.yueting.download

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import java.io.ByteArrayOutputStream
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import org.json.JSONArray
import org.json.JSONObject
import com.makizhang.yueting.model.Album
import com.makizhang.yueting.model.Track

/**
 * Album-level sidecar files for Audiobookshelf: `cover.jpg` and `metadata.json`.
 *
 * Only generated on request and only when each album lives in its own folder,
 * so different books never overwrite each other's sidecars.
 */
object AlbumSidecar {
    const val COVER_FILE = "cover.jpg"
    const val METADATA_FILE = "metadata.json"

    fun coverUrlOf(album: Album?, track: Track): String? =
        album?.coverUrl?.takeIf { it.isNotBlank() } ?: track.coverUrl?.takeIf { it.isNotBlank() }

    /** Builds the JSON document ABS reads for book-level metadata. */
    fun metadataJson(album: Album?, track: Track): String {
        val json = JSONObject()
        val title = album?.title?.takeIf { it.isNotBlank() } ?: track.album
        if (title.isNotBlank()) json.put("title", title.trim())

        val narrator = album?.artist?.takeIf { it.isNotBlank() } ?: track.artist
        if (narrator.isNotBlank()) json.put("narrators", JSONArray().put(narrator.trim()))

        val intro = album?.intro?.takeIf { it.isNotBlank() }
        if (intro != null) json.put("description", intro)

        val category = (album?.raw?.get("categoryTitle") as? String)?.takeIf { it.isNotBlank() }
        if (category != null) {
            json.put("genres", JSONArray().put(category.trim()))
            json.put("tags", JSONArray().put(category.trim()))
        }

        val stamp = epochMillis(album?.raw?.get("createdAt") ?: album?.raw?.get("publishTime"))
        if (stamp != null) {
            val formatter = SimpleDateFormat("yyyy-MM-dd", Locale.US).apply {
                timeZone = TimeZone.getTimeZone("UTC")
            }
            val text = formatter.format(Date(stamp))
            val year = text.take(4).toIntOrNull()
            if (year != null && year in 2000..2100) {
                json.put("publishedDate", text)
                json.put("publishedYear", year)
            }
        }
        return json.toString(2)
    }

    /** Reuses JPEG bytes as-is; converts other image formats to JPEG. */
    fun toJpegBytes(bytes: ByteArray): ByteArray? {
        if (bytes.size < 3) return null
        val isJpeg = (bytes[0].toInt() and 0xFF) == 0xFF && (bytes[1].toInt() and 0xFF) == 0xD8
        if (isJpeg) return bytes
        val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: return null
        return try {
            ByteArrayOutputStream().use { out ->
                if (bitmap.compress(Bitmap.CompressFormat.JPEG, 92, out)) out.toByteArray() else null
            }
        } finally {
            bitmap.recycle()
        }
    }

    private fun epochMillis(value: Any?): Long? {
        val raw = (value as? Number)?.toLong() ?: value?.toString()?.toLongOrNull() ?: return null
        if (raw <= 0) return null
        return if (raw < 100_000_000_000L) raw * 1000L else raw
    }
}
