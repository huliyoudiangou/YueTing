package com.makizhang.yueting.download

import java.io.File
import java.io.FileOutputStream
import java.io.IOException

/**
 * Post-processing for a finished download.
 *
 * Only the MP3 target needs real transcoding: it decodes with MediaCodec and
 * encodes with the pure-Java LAME port. The original file is kept untouched
 * until the converted file has been written completely, so a failed conversion
 * never costs the user the episode they already downloaded.
 */
object AudioTranscoder {
    /** Tag values written into the MP3; [cover] is the raw image, if any. */
    class Tags(
        val title: String,
        val artist: String,
        val album: String,
        val track: String?,
        val cover: ByteArray?,
    )

    /**
     * Converts [source] to MP3 at [bitrateKbps], replacing [target] atomically.
     *
     * The conversion is refused for files the decoder cannot open, and the
     * caller keeps the source when this throws.
     */
    fun toMp3(source: File, target: File, bitrateKbps: Int, tags: Tags) {
        if (!source.isFile || source.length() <= 0) throw IOException("待转换的音频不存在")
        val temporary = File(target.parentFile, "${target.name}.part")
        temporary.parentFile?.mkdirs()
        var encoder: Mp3Encoder? = null
        try {
            FileOutputStream(temporary).use { output ->
                AudioDecoder.decode(
                    source = source,
                    onFormat = { format ->
                        val created = Mp3Encoder(format.sampleRate, format.channels, bitrateKbps)
                        created.setTags(tags.title, tags.artist, tags.album, tags.track, tags.cover)
                        created.start(output)
                        encoder = created
                    },
                    onPcm = { bytes, length ->
                        encoder?.encode(bytes, length, output)
                    },
                )
                val active = encoder ?: throw IOException("没有解码出音频")
                active.finish(output)
                output.flush()
            }
        } catch (error: Exception) {
            runCatching { temporary.delete() }
            throw if (error is IOException) error else IOException("转换为 MP3 失败", error)
        } finally {
            runCatching { encoder?.close() }
        }
        if (temporary.length() <= 0) {
            temporary.delete()
            throw IOException("转换后的文件为空")
        }
        if (!temporary.renameTo(target)) {
            // Some file systems refuse to rename over an existing file.
            target.delete()
            if (!temporary.renameTo(target)) {
                temporary.delete()
                throw IOException("无法写入转换后的文件")
            }
        }
    }
}