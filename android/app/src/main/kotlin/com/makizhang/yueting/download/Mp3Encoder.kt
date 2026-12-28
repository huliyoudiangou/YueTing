package com.makizhang.yueting.download

import de.sciss.jump3r.mp3.BitStream
import de.sciss.jump3r.mp3.BRHist
import de.sciss.jump3r.mp3.GetAudio
import de.sciss.jump3r.mp3.GainAnalysis
import de.sciss.jump3r.mp3.ID3Tag
import de.sciss.jump3r.mp3.Lame
import de.sciss.jump3r.mp3.LameGlobalFlags
import de.sciss.jump3r.mp3.MPEGMode
import de.sciss.jump3r.mp3.Parse
import de.sciss.jump3r.mp3.Presets
import de.sciss.jump3r.mp3.Quantize
import de.sciss.jump3r.mp3.QuantizePVT
import de.sciss.jump3r.mp3.Reservoir
import de.sciss.jump3r.mp3.Takehiro
import de.sciss.jump3r.mp3.VBRTag
import de.sciss.jump3r.mp3.Version
import de.sciss.jump3r.mpg.Common
import de.sciss.jump3r.mpg.Interface
import de.sciss.jump3r.mpg.MPGLib
import java.io.Closeable
import java.io.IOException
import java.io.OutputStream
import kotlin.math.max

/**
 * Encodes raw 16-bit PCM into MP3 with jump3r, a pure-Java port of LAME.
 *
 * Only the low-level LAME API is used: jump3r's convenience wrapper references
 * `javax.sound.sampled`, which Android does not provide. The module graph below
 * mirrors that wrapper's setup and must stay in this order.
 */
class Mp3Encoder(
    sampleRate: Int,
    channels: Int,
    bitrateKbps: Int,
    quality: Int = 5,
) : Closeable {
    private val lame = Lame()
    private val getAudio = GetAudio()
    private val gain = GainAnalysis()
    private val bitStream = BitStream()
    private val presets = Presets()
    private val quantizePvt = QuantizePVT()
    private val quantize = Quantize()
    private val vbrTag = VBRTag()
    private val version = Version()
    private val id3 = ID3Tag()
    private val reservoir = Reservoir()
    private val takehiro = Takehiro()
    private val parse = Parse()
    private val history = BRHist()
    private val mpglib = MPGLib()
    private val interfaceMpg = Interface()
    private val common = Common()

    private val flags: LameGlobalFlags

    private var outputBuffer = ByteArray(0)
    private var closed = false

    init {
        require(channels == 1 || channels == 2) { "只支持单声道或立体声" }
        require(sampleRate in 8000..48000) { "采样率不支持" }
        require(bitrateKbps in BITRATES) { "码率不支持" }
        lame.setModules(gain, bitStream, presets, quantizePvt, quantize, vbrTag, version, id3, mpglib)
        bitStream.setModules(gain, mpglib, version, vbrTag)
        id3.setModules(bitStream, version)
        presets.setModules(lame)
        quantize.setModules(bitStream, reservoir, quantizePvt, takehiro)
        quantizePvt.setModules(takehiro, reservoir, lame.enc.psy)
        reservoir.setModules(bitStream)
        takehiro.setModules(quantizePvt)
        vbrTag.setModules(lame, bitStream, version)
        getAudio.setModules(parse, mpglib)
        parse.setModules(version, id3, presets)
        mpglib.setModules(interfaceMpg, common)
        interfaceMpg.setModules(vbrTag, common)

        flags = lame.lame_init()
        flags.num_channels = channels
        flags.in_samplerate = sampleRate
        flags.brate = bitrateKbps
        flags.quality = quality
        flags.mode = if (channels == 1) MPEGMode.MONO else MPEGMode.JOINT_STEREO
        flags.write_id3tag_automatic = false
        id3.id3tag_init(flags)
    }

    /** Writes the tag fields; cover bytes are the raw image, any common type. */
    fun setTags(title: String, artist: String, album: String, track: String?, cover: ByteArray?) {
        if (title.isEmpty() && artist.isEmpty() && album.isEmpty() && track.isNullOrEmpty() && cover == null) {
            return
        }
        // Only ask for an ID3v2 tag when there is something to put in it.
        id3.id3tag_add_v2(flags)
        if (title.isNotEmpty()) id3.id3tag_set_title(flags, title)
        if (artist.isNotEmpty()) id3.id3tag_set_artist(flags, artist)
        if (album.isNotEmpty()) id3.id3tag_set_album(flags, album)
        if (!track.isNullOrEmpty()) id3.id3tag_set_track(flags, track)
        if (cover != null && cover.isNotEmpty()) id3.id3tag_set_albumart(flags, cover, cover.size)
    }

    /** Initializes the encoder and emits the ID3v2 header at the file start. */
    fun start(output: OutputStream) {
        val result = lame.lame_init_params(flags)
        if (result < 0) throw IOException("MP3 编码参数无效（$result）")
        val tag = ByteArray(TAG_BUFFER)
        val tagLength = id3.lame_get_id3v2_tag(flags, tag, tag.size)
        if (tagLength > 0) output.write(tag, 0, tagLength)
        outputBuffer = ByteArray(OUT_BUFFER)
    }

    /**
     * Encodes one block of interleaved 16-bit little-endian PCM.
     *
     * [length] is the byte count, so it must be even and a multiple of the
     * channel count. Blocks need not be aligned to a frame boundary.
     */
    fun encode(pcm: ByteArray, length: Int, output: OutputStream) {
        if (closed) throw IOException("编码器已关闭")
        val frameBytes = 2 * (if (flags.num_channels == 1) 1 else 2)
        val usable = length - (length % frameBytes)
        if (usable <= 0) return
        val samples = usable / frameBytes
        val left = IntArray(samples)
        val right = if (flags.num_channels == 2) IntArray(samples) else left
        var index = 0
        var sample = 0
        while (sample < samples) {
            val low = pcm[index].toInt() and 0xFF
            val high = pcm[index + 1].toInt()
            left[sample] = (high shl 8) or low
            index += 2
            if (flags.num_channels == 2) {
                val lowR = pcm[index].toInt() and 0xFF
                val highR = pcm[index + 1].toInt()
                right[sample] = (highR shl 8) or lowR
                index += 2
            }
            sample++
        }
        val written = lame.lame_encode_buffer_int(flags, left, right, samples, outputBuffer, 0, outputBuffer.size)
        if (written < 0) throw IOException("MP3 编码失败（$written）")
        if (written > 0) output.write(outputBuffer, 0, written)
    }

    /** Flushes the encoder's delay line and trailing frames. */
    fun finish(output: OutputStream) {
        if (closed) return
        val tail = ByteArray(OUT_BUFFER)
        val written = lame.lame_encode_flush(flags, tail, 0, tail.size)
        if (written < 0) throw IOException("MP3 编码收尾失败（$written）")
        if (written > 0) output.write(tail, 0, written)
    }

    override fun close() {
        if (closed) return
        closed = true
        runCatching { lame.lame_close(flags) }
    }

    companion object {
        val BITRATES = listOf(32, 64, 96, 128, 192)
        private const val OUT_BUFFER = 64 * 1024
        private const val TAG_BUFFER = 256 * 1024

        /** Bytes an MP3 frame block may need for [samples] PCM frames. */
        fun bufferSize(samples: Int): Int = max(OUT_BUFFER, samples * 5 / 4 + 7200)
    }
}