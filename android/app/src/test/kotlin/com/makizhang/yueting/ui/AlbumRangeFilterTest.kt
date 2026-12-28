package com.makizhang.yueting.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import com.makizhang.yueting.model.Album
import com.makizhang.yueting.model.AlbumPage
import com.makizhang.yueting.model.Track

class AlbumRangeFilterTest {
    private fun track(num: Int) = Track(rawId = num.toString(), title = "第$num 集", albumId = "998", orderNo = num, duration = 100.0)

    @Test
    fun `range filter uses natural episode ordinal regardless of list direction`() {
        // 500..401 loaded (latest 100 in descending order). Filtering 1..100 locally must be empty.
        val descPage = AlbumPage(
            album = Album(rawId = "998", title = "新闻早餐", total = 500),
            tracks = (500 downTo 401).map { track(it) },
            page = 1,
            pageSize = 200,
            total = 500,
        )
        val s = UiState(album = descPage, albumRangeStart = 1, albumRangeEnd = 100)
        assertEquals(0, s.albumTracks().size, "unloaded range must not fake-match loaded count")

        // Once 1..100 pages are fetched into state, filtering returns all 100 episodes.
        val full = (descPage.tracks + (1..100).map { track(it) })
        val s2 = UiState(album = descPage.copy2(full), albumRangeStart = 1, albumRangeEnd = 100)
        assertEquals(100, s2.albumTracks().size)
        assertEquals(1, s2.albumTracks().first().orderNo)
        assertEquals(100, s2.albumTracks().last().orderNo)
    }

    private fun AlbumPage.copy2(newTracks: List<Track>) =
        AlbumPage(album = album, tracks = newTracks, page = page, pageSize = pageSize, total = total)
}
