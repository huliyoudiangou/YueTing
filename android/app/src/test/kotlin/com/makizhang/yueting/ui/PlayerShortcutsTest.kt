package com.makizhang.yueting.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class PlayerShortcutsTest {
    @Test
    fun `default keeps the four actions the bar always showed`() {
        assertEquals(
            listOf(PlayerShortcut.Speed, PlayerShortcut.Sleep, PlayerShortcut.Skip, PlayerShortcut.Danmaku),
            PlayerShortcut.default,
        )
        assertEquals(
            PlayerShortcut.default,
            PlayerShortcut.normalize(PlayerShortcut.default.map { it.id }),
        )
    }

    @Test
    fun `unknown and duplicate ids are dropped in order`() {
        val normalized = PlayerShortcut.normalize(
            listOf("speed", "nope", "speed", "queue", "danmaku"),
        )
        assertEquals(
            listOf(PlayerShortcut.Speed, PlayerShortcut.Queue, PlayerShortcut.Danmaku),
            normalized,
        )
    }

    @Test
    fun `more than four ids are truncated`() {
        val ids = PlayerShortcut.entries.map { it.id }
        val normalized = PlayerShortcut.normalize(ids)
        assertEquals(PlayerShortcut.MAX, normalized.size)
        assertEquals(PlayerShortcut.entries.take(PlayerShortcut.MAX), normalized)
    }

    @Test
    fun `an empty selection is valid and shows only more`() {
        assertTrue(PlayerShortcut.normalize(emptyList()).isEmpty())
        assertTrue(PlayerShortcut.normalize(listOf("missing")).isEmpty())
    }

    @Test
    fun `every id round trips`() {
        for (action in PlayerShortcut.entries) {
            assertEquals(action, PlayerShortcut.of(action.id))
        }
        assertEquals(null, PlayerShortcut.of(""))
    }
}