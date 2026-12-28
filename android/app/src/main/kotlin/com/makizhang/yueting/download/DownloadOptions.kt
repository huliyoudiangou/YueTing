package com.makizhang.yueting.download

import com.makizhang.yueting.model.Track

/**
 * User-tunable shape of the download queue.
 *
 * [nameTemplate] uses the tokens below; anything else is copied verbatim. A
 * template is a file name, never a path, so a stray separator is rejected at
 * save time instead of silently writing outside the download folder.
 */
data class DownloadOptions(
    val albumFolder: Boolean = true,
    val nameTemplate: String = DEFAULT_TEMPLATE,
    /** SAF tree URI picked in the system file manager; empty = app folder. */
    val safTree: String = "",
    val parallelism: Int = 2,
    /** `original` keeps the served container; `mp3` transcodes after download. */
    val format: String = FORMAT_ORIGINAL,
    val mp3Bitrate: Int = 96,
    /** Write title/artist/album/集数 into a converted MP3. */
    val embedTags: Boolean = true,
    /** Download the album cover and embed it as ID3 artwork. */
    val embedCover: Boolean = true,
    /** Also save cover.jpg into each album subfolder (Audiobookshelf). */
    val downloadCover: Boolean = false,
    /** Also save metadata.json into each album subfolder (Audiobookshelf). */
    val absMetadata: Boolean = false,
) {
    companion object {
        /**
         * Padded episode number plus title, e.g. `0067-第67集 惺惺相惜`.
         *
         * A fixed four-digit prefix keeps alphabetical sort order identical to
         * episode order on every filesystem, NAS and cloud drive.
         */
        const val DEFAULT_TEMPLATE = "{order:4}-{title}"

        /** The template used before the padded prefix became the default. */
        private const val LEGACY_TEMPLATE = "{number}"

        const val FORMAT_ORIGINAL = "original"
        const val FORMAT_MP3 = "mp3"
        val FORMATS = listOf(FORMAT_ORIGINAL to "原始格式", FORMAT_MP3 to "MP3")
        val MP3_BITRATES = listOf(32, 64, 96, 128, 192)

        /** Tokens the template understands, shown in the settings hint. */
        val TOKENS = listOf(
            "{number}", "{order}", "{episode}", "{order:4}", "{title}", "{album}", "{artist}",
        )

        private const val MAX_NAME = 120
        private const val MAX_FOLDER = 60

        /**
         * A token with an optional zero-pad width, e.g. `{order:4}`.
         *
         * Both braces are escaped because Android's regex engine (ICU) treats a
         * bare `}` as a syntax error, unlike the desktop JVM.
         */
        private val TOKEN =
            Regex("\\{(number|order|episode|title|album|artist)(?::(\\d{1,3}))?\\}")

        /**
         * Answers with the reason a template is unusable, or an empty string.
         *
         * Mirrors what the renderer needs: at least one known token, no path
         * separators and no characters a file system would refuse.
         */
        fun validateTemplate(value: String): String {
            // A colon inside a known token ({order:4}) is padding syntax, not a
            // path separator: check forbidden characters on literal text only.
            val literal = TOKEN.replace(value, "")
            return when {
                value.isBlank() -> "文件名格式不能为空"
                literal.any { it in "/\\:*?\"<>|\n\r\t" } ->
                    "文件名格式不能包含路径或非法字符；要换目录请用「选择文件夹」"
                TOKEN.find(value) == null -> "文件名格式需包含变量，例如 {order:4} 或 {title}"
                value.length > MAX_NAME -> "文件名格式过长"
                else -> ""
            }
        }

        /** Renders [template] for [track], always safe to use as one file name. */
        fun render(track: Track, template: String): String {
            val base = template.ifBlank { DEFAULT_TEMPLATE }
            val rendered = TOKEN.replace(base) { match ->
                val value = when (match.groupValues[1]) {
                    "number" -> track.number
                    "order" -> (track.orderNo ?: track.episode)?.toString() ?: track.number
                    "episode" -> (track.episode ?: track.orderNo)?.toString() ?: track.number
                    "title" -> track.title
                    "album" -> track.album
                    "artist" -> track.artist
                    else -> match.value
                }
                val width = match.groupValues[2].toIntOrNull() ?: 0
                // Padding only makes sense for numeric tokens.
                if (width in 1..12 && value.all { it.isDigit() }) {
                    value.padStart(width, '0')
                } else {
                    value
                }
            }
            val cleaned = sanitize(rendered, MAX_NAME)
            return cleaned.ifEmpty { track.number }
        }

        /** Album folder name, or null when the track has no album title. */
        fun folderName(track: Track): String? {
            val name = sanitize(track.album, MAX_FOLDER)
            if (name.isNotEmpty()) return name
            return track.albumKey.takeIf { it.isNotEmpty() }?.let { "album-$it" }
        }

        /**
         * Stored value of [nameTemplate], upgraded when it is still the old
         * default. A value the user actually typed is left untouched.
         */
        fun fromStoredTemplate(value: String?): String {
            val stored = value?.takeIf { it.isNotBlank() } ?: return DEFAULT_TEMPLATE
            return if (stored == LEGACY_TEMPLATE) DEFAULT_TEMPLATE else stored
        }

        private fun sanitize(value: String, limit: Int): String =
            value.replace(Regex("[\\\\/:*?\"<>|\\p{Cntrl}]"), "_")
                .trim()
                .trim('.')
                .take(limit)
    }
}
