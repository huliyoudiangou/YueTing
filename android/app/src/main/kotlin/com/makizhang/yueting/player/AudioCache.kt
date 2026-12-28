package com.makizhang.yueting.player

import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import java.io.File

/**
 * On-disk cache for streamed audio.
 *
 * Signed media URLs change on every resolve, so ExoPlayer's default cache key
 * (the URL) would never hit. Callers therefore pass a stable key built from the
 * track, the quality and the account, and the cache survives URL rotation.
 *
 * The cache is deliberately bounded: re-listening to an episode should not
 * silently grow into a second download library. Completed downloads stay in
 * their own directory and are never touched here.
 */
@OptIn(UnstableApi::class)
object AudioCache {
    /** Cap on streamed audio; 512 MiB is roughly 15 hours at 64 kbit. */
    private const val MAX_BYTES = 512L * 1024 * 1024

    @Volatile
    private var cache: SimpleCache? = null

    /** Opens the single process-wide cache, creating its directory on demand. */
    @Synchronized
    fun open(context: Context): SimpleCache {
        cache?.let { return it }
        val directory = File(context.applicationContext.cacheDir, "audio-cache").apply { mkdirs() }
        val created = SimpleCache(
            directory,
            LeastRecentlyUsedCacheEvictor(MAX_BYTES),
            StandaloneDatabaseProvider(context.applicationContext),
        )
        cache = created
        return created
    }

    /** Stable key: the URL rotates, the track, quality and account do not. */
    fun key(mediaId: String, quality: String, account: String?): String =
        "$mediaId|${quality.ifEmpty { "auto" }}|${account ?: "anonymous"}"

    /** ExoPlayer data source that reads the cache first and the network after it. */
    fun dataSourceFactory(context: Context): CacheDataSource.Factory =
        CacheDataSource.Factory()
            .setCache(open(context))
            .setUpstreamDataSourceFactory(DefaultDataSource.Factory(context))
            .setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)

    /** Bytes currently held by the cache, or 0 when it was never opened. */
    fun sizeBytes(context: Context): Long = runCatching { open(context).cacheSpace }.getOrDefault(0L)

    /** Drops every cached object; the next play fetches it again. */
    fun clear(context: Context) {
        runCatching { open(context).keys.toList() }.getOrDefault(emptyList()).forEach { key ->
            runCatching { open(context).removeResource(key) }
        }
    }
}