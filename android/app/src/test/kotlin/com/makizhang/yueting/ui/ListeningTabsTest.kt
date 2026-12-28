package com.makizhang.yueting.ui

import kotlin.test.Test
import kotlin.test.assertEquals

class ListeningTabsTest {

    @Test
    fun `a fresh install shows every tab in the default order`() {
        assertEquals(ListeningTabs.normalize(emptyList()), ListeningTabs.defaultOrder)
        assertEquals(
            listOf(
                ListeningTabs.HISTORY,
                ListeningTabs.FAVORITES,
                ListeningTabs.UPDATES,
                ListeningTabs.SUBSCRIPTIONS,
                ListeningTabs.BOOKMARKS,
            ),
            ListeningTabs.defaultOrder,
        )
    }

    @Test
    fun `the saved order wins`() {
        val saved = listOf(ListeningTabs.HISTORY, ListeningTabs.UPDATES)
        assertEquals(
            listOf(
                ListeningTabs.HISTORY,
                ListeningTabs.UPDATES,
                ListeningTabs.FAVORITES,
                ListeningTabs.SUBSCRIPTIONS,
                ListeningTabs.BOOKMARKS,
            ),
            ListeningTabs.normalize(saved),
        )
    }

    @Test
    fun `an untouched legacy order is upgraded to the new default`() {
        val legacy = listOf(
            ListeningTabs.UPDATES,
            ListeningTabs.SUBSCRIPTIONS,
            ListeningTabs.HISTORY,
            ListeningTabs.FAVORITES,
            ListeningTabs.BOOKMARKS,
        )
        assertEquals(ListeningTabs.defaultOrder, ListeningTabs.normalize(legacy))
    }

    @Test
    fun `unknown and repeated keys are dropped, never hiding a tab`() {
        val saved = listOf("gone", ListeningTabs.FAVORITES, ListeningTabs.FAVORITES)
        val order = ListeningTabs.normalize(saved)
        assertEquals(ListeningTabs.FAVORITES, order.first())
        assertEquals(5, order.size)
        assertEquals(order.size, order.distinct().size)
    }

    @Test
    fun `moving keeps every tab and swaps neighbours`() {
        val base = ListeningTabs.defaultOrder
        val moved = ListeningTabs.move(base, 0, 2)
        assertEquals(
            listOf(
                ListeningTabs.FAVORITES,
                ListeningTabs.UPDATES,
                ListeningTabs.HISTORY,
                ListeningTabs.SUBSCRIPTIONS,
                ListeningTabs.BOOKMARKS,
            ),
            moved,
        )
        assertEquals(base.toSet(), moved.toSet())
    }

    @Test
    fun `moves past either end are ignored`() {
        val base = ListeningTabs.defaultOrder
        assertEquals(base, ListeningTabs.move(base, 0, -1))
        assertEquals(base, ListeningTabs.move(base, base.lastIndex, 1))
        assertEquals(base, ListeningTabs.move(base, 9, 1))
    }
}