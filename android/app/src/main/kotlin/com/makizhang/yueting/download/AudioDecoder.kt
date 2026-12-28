package com.makizhang.yueting.download

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import java.io.File
import java.io.IOException

/**
 * Decodes an audio file into raw 16-bit PCM for the MP3 encoder.
 *
 * Android has no MP3 encoder but every device can decode the AAC/MP3/FLAC
 * containers Ximalaya serves, so decoding is delegated to MediaCodec and only
 * the encoding step is handled in Java.
 */
object AudioDecoder {
    private const val TIMEOUT_US = 10_000L

    class PcmFormat(val sampleRate: Int, val channels: Int)

    /**
     * Streams decoded PCM to [onPcm] in arbitrary block sizes.
     *
     * [onFormat] is called once with the decoder's output layout, before any
     * PCM is delivered, so the encoder can be configured for that rate.
     */
    fun decode(
        source: File,
        onFormat: (PcmFormat) -> Unit,
        onPcm: (ByteArray, Int) -> Unit,
    ) {
        val extractor = MediaExtractor()
        var codec: MediaCodec? = null
        try {
            extractor.setDataSource(source.absolutePath)
            var track = -1
            var format: MediaFormat? = null
            for (index in 0 until extractor.trackCount) {
                val candidate = extractor.getTrackFormat(index)
                val mime = candidate.getString(MediaFormat.KEY_MIME) ?: continue
                if (mime.startsWith("audio/")) {
                    track = index
                    format = candidate
                    break
                }
            }
            if (track < 0 || format == null) throw IOException("文件里没有音频轨道")
            extractor.selectTrack(track)
            // Ask for 16-bit PCM; some decoders otherwise emit float samples.
            format.setInteger(MediaFormat.KEY_PCM_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
            val mime = format.getString(MediaFormat.KEY_MIME) ?: throw IOException("无法识别音频格式")
            val decoder = MediaCodec.createDecoderByType(mime)
            codec = decoder
            decoder.configure(format, null, null, 0)
            decoder.start()

            val bufferInfo = MediaCodec.BufferInfo()
            var inputDone = false
            var outputDone = false
            var notified = false
            while (!outputDone) {
                if (!inputDone) {
                    val inputIndex = decoder.dequeueInputBuffer(TIMEOUT_US)
                    if (inputIndex >= 0) {
                        val input = decoder.getInputBuffer(inputIndex)
                        if (input == null) {
                            decoder.queueInputBuffer(inputIndex, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                            inputDone = true
                        } else {
                            val size = extractor.readSampleData(input, 0)
                            if (size < 0) {
                                decoder.queueInputBuffer(inputIndex, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                                inputDone = true
                            } else {
                                decoder.queueInputBuffer(inputIndex, 0, size, extractor.sampleTime, 0)
                                extractor.advance()
                            }
                        }
                    }
                }
                val outputIndex = decoder.dequeueOutputBuffer(bufferInfo, TIMEOUT_US)
                when {
                    outputIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        val out = decoder.outputFormat
                        val rate = out.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                        val channels = out.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                        val encoding = if (out.containsKey(MediaFormat.KEY_PCM_ENCODING)) {
                            out.getInteger(MediaFormat.KEY_PCM_ENCODING)
                        } else {
                            AudioFormat.ENCODING_PCM_16BIT
                        }
                        // The MP3 encoder only understands 16-bit samples; a
                        // float or 24-bit decoder output must fail loudly so the
                        // caller can keep the original file.
                        if (encoding != AudioFormat.ENCODING_PCM_16BIT) {
                            throw IOException("音频解码格式不受支持（$encoding）")
                        }
                        if (!notified && rate > 0 && channels in 1..2) {
                            notified = true
                            onFormat(PcmFormat(rate, channels))
                        }
                    }

                    outputIndex >= 0 -> {
                        if (bufferInfo.size > 0) {
                            val buffer = decoder.getOutputBuffer(outputIndex)
                            if (buffer != null) {
                                buffer.position(bufferInfo.offset)
                                buffer.limit(bufferInfo.offset + bufferInfo.size)
                                val bytes = ByteArray(bufferInfo.size)
                                buffer.get(bytes)
                                onPcm(bytes, bytes.size)
                            }
                        }
                        decoder.releaseOutputBuffer(outputIndex, false)
                        if (bufferInfo.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) outputDone = true
                    }
                }
            }
        } finally {
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            runCatching { extractor.release() }
        }
    }
}