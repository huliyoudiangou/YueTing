package com.makizhang.yueting.download

import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import org.json.JSONObject
import org.junit.jupiter.api.Test
import com.makizhang.yueting.model.Album
import com.makizhang.yueting.model.Track

class AlbumSidecarTest {
    private val track = Track(
        rawId = "372983872",
        title = "第105集 烂泥上墙",
        artist = "演播A",
        album = "余罪：我的刑侦笔记|张一山主演网剧",
        albumId = "43287469",
        duration = 691.0,
        coverUrl = "https://imagev2.xmcdn.com/cover_track.jpg",
    )

    @Test
    fun `sidecar options default to off`() {
        val options = DownloadOptions()
        assertFalse(options.downloadCover)
        assertFalse(options.absMetadata)
        assertTrue(options.albumFolder)
    }

    @Test
    fun `metadata uses album fields and omits empty authors`() {
        val album = Album(
            rawId = "43287469",
            title = "余罪：我的刑侦笔记",
            artist = "宝木中阳",
            intro = "刑侦有声剧简介",
            coverUrl = "https://imagev2.xmcdn.com/album_cover.jpg",
            raw = mapOf("createdAt" to 1704067200000L, "categoryTitle" to "小说"),
        )
        val json = JSONObject(AlbumSidecar.metadataJson(album, track))
        assertEquals("余罪：我的刑侦笔记", json.getString("title"))
        assertEquals("宝木中阳", json.getJSONArray("narrators").getString(0))
        assertEquals("刑侦有声剧简介", json.getString("description"))
        assertEquals("小说", json.getJSONArray("tags").getString(0))
        assertEquals("2024-01-01", json.getString("publishedDate"))
        assertEquals(2024, json.getInt("publishedYear"))
        assertFalse(json.has("authors"))
    }

    @Test
    fun `metadata falls back to track when album detail is unavailable`() {
        val json = JSONObject(AlbumSidecar.metadataJson(null, track))
        assertEquals(track.album, json.getString("title"))
        assertEquals("演播A", json.getJSONArray("narrators").getString(0))
        assertEquals(track.coverUrl, AlbumSidecar.coverUrlOf(null, track))
    }

    @Test
    fun `jpeg bytes pass through unchanged`() {
        val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 1)
        assertEquals(jpeg.size, AlbumSidecar.toJpegBytes(jpeg)?.size)
        assertNull(AlbumSidecar.toJpegBytes(byteArrayOf(1, 2)))
    }
}
