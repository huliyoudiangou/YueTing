package com.makizhang.yueting.download

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import com.makizhang.yueting.model.Track

class DownloadOptionsTest {
    private val track = Track(
        rawId = "123456",
        title = "第一章 开始",
        artist = "主播",
        album = "测试专辑",
        albumId = "998",
        orderNo = 3,
        episode = 5,
    )

    @Test
    fun `renders each token and leaves unknown text alone`() {
        assertEquals("123456", DownloadOptions.render(track, "{number}"))
        assertEquals("3 - 第一章 开始", DownloadOptions.render(track, "{order} - {title}"))
        assertEquals("5", DownloadOptions.render(track, "{episode}"))
        assertEquals("测试专辑 - 第一章 开始", DownloadOptions.render(track, "{album} - {title}"))
        assertEquals("主播", DownloadOptions.render(track, "{artist}"))
        assertEquals("xmly-123456", DownloadOptions.render(track, "xmly-{number}"))
    }

    @Test
    fun `an order token can be zero padded for stable file ordering`() {
        assertEquals("0003-第一章 开始", DownloadOptions.render(track, "{order:4}-{title}"))
        assertEquals("003", DownloadOptions.render(track, "{order:3}"))
        // Width is only applied to numeric tokens, never to the title.
        assertEquals("第一章 开始", DownloadOptions.render(track, "{title:4}"))
        // The default template produces the padded prefix people expect.
        assertEquals("0003-第一章 开始", DownloadOptions.render(track, ""))
    }

    @Test
    fun `the legacy default template is upgraded but custom ones are kept`() {
        assertEquals(DownloadOptions.DEFAULT_TEMPLATE, DownloadOptions.fromStoredTemplate(null))
        assertEquals(DownloadOptions.DEFAULT_TEMPLATE, DownloadOptions.fromStoredTemplate("{number}"))
        assertEquals("{number}-{title}", DownloadOptions.fromStoredTemplate("{number}-{title}"))
    }

    @Test
    fun `invalid characters cannot escape the download folder`() {
        val rendered = DownloadOptions.render(
            Track("1", title = "../..\\evil/name", album = "a/b"),
            "{title}",
        )
        assertTrue(!rendered.contains("/"), rendered)
        assertTrue(!rendered.contains("\\"), rendered)
        assertTrue(!rendered.startsWith("."), rendered)
    }

    @Test
    fun `an empty template falls back to the padded number and title`() {
        assertEquals("0003-第一章 开始", DownloadOptions.render(track, "   "))
    }

    @Test
    fun `validation explains every rejected template`() {
        assertEquals("", DownloadOptions.validateTemplate("{number} - {title}"))
        assertEquals("", DownloadOptions.validateTemplate(DownloadOptions.DEFAULT_TEMPLATE))
        assertEquals("", DownloadOptions.validateTemplate("{order:4}-{title}"))
        assertEquals("文件名格式不能为空", DownloadOptions.validateTemplate("  "))
        assertTrue(DownloadOptions.validateTemplate("a/b").contains("路径"))
        assertTrue(DownloadOptions.validateTemplate("C:/{title}").contains("路径"))
        assertTrue(DownloadOptions.validateTemplate("{title}:副标题").contains("路径"))
        assertTrue(DownloadOptions.validateTemplate("固定名字").contains("变量"))
    }

    @Test
    fun `album folder falls back to the album id when the title is missing`() {
        assertEquals("测试专辑", DownloadOptions.folderName(track))
        assertEquals("album-998", DownloadOptions.folderName(Track("1", albumId = "998")))
    }
}