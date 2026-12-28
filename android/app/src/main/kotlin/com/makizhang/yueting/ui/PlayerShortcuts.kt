package com.makizhang.yueting.ui

/**
 * Actions that can be pinned to the player's quick bar.
 *
 * The bar shows at most [MAX] pinned actions plus a permanent 更多 entry, so a
 * user who only ever uses speed and sleep does not have to scroll past actions
 * they never touch. Pinned ids are stored as strings, which keeps old saved
 * values readable when an action is renamed or removed.
 */
enum class PlayerShortcut(val id: String, val label: String) {
    Speed("speed", "倍速"),
    Sleep("sleep", "定时"),
    Skip("skip", "跳过头尾"),
    Danmaku("danmaku", "弹幕"),
    Bookmark("bookmark", "书签"),
    Queue("queue", "播放列表"),
    Favorite("favorite", "收藏"),
    Comments("comments", "评论"),
    ;

    companion object {
        const val MAX = 4

        /** The four the bar showed before it became configurable. */
        val default: List<PlayerShortcut> = listOf(Speed, Sleep, Skip, Danmaku)

        fun of(id: String): PlayerShortcut? = entries.firstOrNull { it.id == id }

        /**
         * Drops unknown and duplicate ids and stops at [MAX].
         *
         * An empty list is valid: the bar then only shows 更多, which is how a
         * user who wants a minimal player can hide every shortcut.
         */
        fun normalize(ids: List<String>): List<PlayerShortcut> {
            val result = mutableListOf<PlayerShortcut>()
            for (id in ids) {
                val action = of(id) ?: continue
                if (action in result) continue
                result += action
                if (result.size == MAX) break
            }
            return result
        }
    }
}