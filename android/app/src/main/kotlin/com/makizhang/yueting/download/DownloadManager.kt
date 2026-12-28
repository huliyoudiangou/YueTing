package com.makizhang.yueting.download

import android.content.Context
import android.net.Uri
import androidx.documentfile.provider.DocumentFile
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import com.makizhang.yueting.data.AppLog
import com.makizhang.yueting.data.AppStorage
import com.makizhang.yueting.model.Album
import com.makizhang.yueting.model.ResolvedAudio
import com.makizhang.yueting.model.Track
import com.makizhang.yueting.model.XmlyException

/**
 * Offline episode queue.
 *
 * Files land in the app's private external directory, so they disappear with an
 * uninstall; the task list is persisted in `state.json` so a restart keeps
 * paused and failed rows visible.
 *
 * Downloads run one at a time — a phone on a metered link handles a serial queue
 * better than three parallel connections, and the progress the user sees is
 * honest about what is happening.
 */
class DownloadManager(
    context: Context,
    private val store: AppStorage,
    /** Where finished files live; created on demand. */
    private val directory: () -> File,
    /** Fresh playable URL: (track, quality, sourceAccountIdentity). */
    private val resolve: suspend (Track, String, String) -> ResolvedAudio,
    private val quality: () -> String = { "auto" },
    /** True while the queue is working, so the caller can hold a service. */
    private val onRunning: (Boolean) -> Unit = {},
    /** Folder and file naming, read for every task as it starts. */
    private val options: () -> DownloadOptions = { DownloadOptions() },
    /** Album header info used by cover/metadata sidecars; optional and cached. */
    private val albumInfo: suspend (String) -> Album? = { null },
) {
    private val appContext = context.applicationContext
    private val http = OkHttpClient()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val albumInfoCache = java.util.concurrent.ConcurrentHashMap<String, Album>()
    private val sidecarLock = Any()

    private val _tasks = MutableStateFlow(load())
    val tasks: StateFlow<List<DownloadTask>> = _tasks.asStateFlow()

    private var pump: Job? = null
    /** One running transfer per task id, so pausing one never stops another. */
    private val jobs = java.util.concurrent.ConcurrentHashMap<String, Job>()

    init {
        // A restored backup or a cleared cache leaves rows pointing at files
        // that no longer exist; drop them before the user sees them.
        pruneMissing()
    }

    // ------------------------------------------------------------- public API

    /**
     * Adds [tracks] to the queue, skipping what is already there.
     *
     * [quality] overrides the global setting for these episodes only, which is
     * how "download this one in HD" works without touching playback.
     */
    /**
     * Adds [tracks] to the queue, skipping what is already finished or running.
     *
     * Rows that already exist but are paused or failed are requeued instead of
     * ignored, so tapping "下载当前集" on the player page really starts them.
     *
     * [quality] overrides the global setting for these episodes only, which is
     * how "download this one in HD" works without touching playback.
     */
    fun enqueue(tracks: List<Track>, quality: String? = null, accountIdentity: String = "") {
        if (tracks.isEmpty()) return
        val known = _tasks.value.map { it.id }.toSet()
        val added = tracks.filterNot { it.id in known }.map { track ->
            DownloadTask(
                track = track,
                path = fileFor(track).absolutePath,
                requestQuality = quality,
                accountIdentity = accountIdentity,
            )
        }
        val ids = tracks.map { it.id }.toSet()
        var requeued = 0
        _tasks.update { list ->
            list.map { task ->
                if (task.id in ids && task.state in setOf(DownloadState.PAUSED, DownloadState.FAILED)) {
                    requeued++
                    task.copy(
                        state = DownloadState.QUEUED,
                        error = null,
                        accountIdentity = task.accountIdentity.ifEmpty { accountIdentity },
                    )
                } else {
                    task
                }
            } + added
        }
        AppLog.i("download", "enqueue add=${added.size} requeued=$requeued")
        if (added.isEmpty() && requeued == 0) return
        persist()
        start()
    }

    fun pause(id: String) = pause(listOf(id))

    /** Pauses every unfinished task in [ids]; one write for a whole book. */
    fun pause(ids: Collection<String>) {
        val targets = ids.toSet()
        val hits = _tasks.value.filter { it.id in targets && it.state != DownloadState.DONE }
        if (hits.isEmpty()) return
        val running = hits.any { it.state == DownloadState.RUNNING }
        _tasks.update { list ->
            list.map {
                if (it.id in targets && it.state != DownloadState.DONE) it.copy(state = DownloadState.PAUSED) else it
            }
        }
        // The loop stops after the current write and re-reads the state.
        if (running) hits.forEach { jobs[it.id]?.cancel() }
        persist()
    }

    fun resume(id: String) = resume(listOf(id))

    /** Requeues every paused or failed task in [ids]. */
    fun resume(ids: Collection<String>) {
        val targets = ids.toSet()
        val waiting = setOf(DownloadState.PAUSED, DownloadState.FAILED, DownloadState.QUEUED)
        if (_tasks.value.none { it.id in targets && it.state in waiting }) return
        _tasks.update { list ->
            list.map {
                if (it.id in targets && it.state in waiting) it.copy(state = DownloadState.QUEUED, error = null) else it
            }
        }
        persist()
        start()
    }

    /** Removes the row and its file; the queue moves on. */
    fun remove(id: String) = remove(listOf(id))

    /** Removes every task in [ids] together with its file. */
    fun remove(ids: Collection<String>) {
        val targets = ids.toSet()
        val gone = _tasks.value.filter { it.id in targets }
        if (gone.isEmpty()) return
        if (gone.any { it.state == DownloadState.RUNNING }) gone.forEach { jobs[it.id]?.cancel() }
        gone.forEach {
            deletePath(it.path)
            deleteSafCopy(it, it.path)
        }
        _tasks.update { list -> list.filterNot { it.id in targets } }
        persist()
    }

    fun retry(id: String) = resume(id)

    /** Deletes every finished episode; paused or failed rows are kept. */
    fun clearFinished() {
        val finished = _tasks.value.filter { it.state == DownloadState.DONE }
        finished.forEach {
            deletePath(it.path)
            deleteSafCopy(it, it.path)
        }
        _tasks.update { list -> list.filterNot { it.state == DownloadState.DONE } }
        persist()
    }

    /** Deletes everything, files included. */
    fun clearAll() {
        jobs.values.forEach { it.cancel() }
        _tasks.value.forEach {
            deletePath(it.path)
            deleteSafCopy(it, it.path)
        }
        _tasks.update { emptyList() }
        persist()
    }

    /** Local file for [trackId], or null when the episode is not downloaded. */
    fun localFile(trackId: String): File? {
        val task = _tasks.value.firstOrNull { it.id == trackId } ?: return null
        if (task.state != DownloadState.DONE) return null
        if (task.path.startsWith("content://")) return null
        return File(task.path).takeIf { it.isFile && it.length() > 0 }
    }

    /**
     * Playable URL for a downloaded episode: a file URI for the app folder, or
     * the SAF content URI when the user picked a folder in the file manager.
     */
    fun localUri(trackId: String): String? {
        val task = _tasks.value.firstOrNull { it.id == trackId } ?: return null
        if (task.state != DownloadState.DONE) return null
        if (task.path.startsWith("content://")) return task.path
        return File(task.path).takeIf { it.isFile && it.length() > 0 }?.toURI()?.toString()
    }

    fun hasLocal(trackId: String): Boolean = localUri(trackId) != null

    fun totalBytes(): Long =
        _tasks.value.filter { it.state == DownloadState.DONE }.sumOf { sizeOf(it.path) }

    /** Drops rows whose file vanished (cleared cache, restored backup). */
    fun pruneMissing() {
        val gone = _tasks.value.filter { it.state == DownloadState.DONE && !existsPath(it.path) }
        if (gone.isEmpty()) return
        _tasks.update { list -> list.filterNot { task -> gone.any { it.id == task.id } } }
        persist()
    }

    private fun sizeOf(path: String): Long =
        if (path.startsWith("content://")) {
            runCatching {
                DocumentFile.fromSingleUri(appContext, Uri.parse(path))?.length() ?: 0L
            }.getOrDefault(0L)
        } else {
            File(path).length()
        }

    private fun existsPath(path: String): Boolean =
        if (path.startsWith("content://")) {
            runCatching {
                DocumentFile.fromSingleUri(appContext, Uri.parse(path))?.exists() == true
            }.getOrDefault(false)
        } else {
            File(path).isFile
        }

    private fun deletePath(path: String): Boolean = runCatching {
        if (path.startsWith("content://")) {
            appContext.contentResolver.delete(Uri.parse(path), null, null) > 0
        } else {
            File(path).delete()
        }
    }.getOrDefault(false)

    // ---------------------------------------------------------------- engine

    private fun start() {
        if (pump?.isActive == true) return
        onRunning(true)
        DownloadService.start(appContext)
        pump = scope.launch {
            try {
                while (true) {
                    jobs.entries.removeAll { it.value.isCompleted }
                    val running = jobs.size
                    val next = _tasks.value.firstOrNull {
                        it.state == DownloadState.QUEUED && !jobs.containsKey(it.id)
                    }
                    if (next != null && running < options().parallelism.coerceIn(1, MAX_PARALLEL)) {
                        jobs[next.id] = launch { download(next) }
                        continue
                    }
                    // Nothing queued and no transfer left: the queue is idle.
                    if (running == 0 && next == null) break
                    delay(200)
                }
            } finally {
                pump = null
                onRunning(false)
                DownloadService.stop(appContext)
                persist()
            }
        }
    }

    private suspend fun download(task: DownloadTask) {
        // A pause issued while the task waited in the queue must win over the
        // worker that was already scheduled for it.
        if (_tasks.value.firstOrNull { it.id == task.id }?.state != DownloadState.QUEUED) return
        update(task.id) { it.copy(state = DownloadState.RUNNING, error = null) }
        persist()
        var attempt = 0
        while (true) {
            // A paused or deleted row must not be written to any more.
            if (_tasks.value.firstOrNull { it.id == task.id }?.state != DownloadState.RUNNING) return
            val result = runCatching { fetch(task) }
            if (result.isSuccess) {
                var path = result.getOrThrow()
                val shape = options()
                if (shape.format == DownloadOptions.FORMAT_MP3 &&
                    !path.endsWith(".mp3", ignoreCase = true)
                ) {
                    // A failed conversion must not lose the downloaded episode:
                    // keep the original and remember why it was not converted.
                    val converted = runCatching { transcode(task, path, shape) }
                    converted.onFailure { error ->
                        update(task.id) { it.copy(error = describe(error)) }
                    }
                    path = converted.getOrDefault(path)
                }
                update(task.id) {
                    val length = File(path).length()
                    it.copy(state = DownloadState.DONE, received = length, total = length, path = path)
                }
                persist()
                // "选择文件夹" (SAF): the picked folder becomes the only home for
                // the file. Move the local copy there and store its content URI.
                val exported = exportToSaf(task.id, path)
                if (exported != null) {
                    update(task.id) { it.copy(path = exported) }
                    persist()
                }
                runCatching { writeAlbumSidecars(task.id) }.onFailure { error ->
                    AppLog.w("download", "sidecar failed ${task.id}: ${error.message}")
                }
                return
            }
            val error = result.exceptionOrNull()
            if (error is kotlinx.coroutines.CancellationException) return
            // Signed CDN links expire; a stale URL is the usual cause of a 403
            // or 404, so re-resolve once before giving up.
            val stale = (error as? IOException)?.message?.contains("HTTP 4") == true
            if (stale && attempt < 2) {
                attempt++
                continue
            }
            update(task.id) { it.copy(state = DownloadState.FAILED, error = describe(error)) }
            persist()
            return
        }
    }

    /**
     * Converts a finished download to MP3 and answers with the new path.
     *
     * The source is deleted only after the converted file exists, so an error
     * leaves the original episode in place.
     */
    private fun transcode(task: DownloadTask, sourcePath: String, shape: DownloadOptions): String {
        val source = File(sourcePath)
        val target = File(source.parentFile, "${source.nameWithoutExtension}.mp3")
        val cover = if (shape.embedCover) {
            task.track.coverUrl
                ?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
                ?.let { fetchCover(it) }
        } else {
            null
        }
        val tags = if (shape.embedTags) {
            AudioTranscoder.Tags(
                title = task.track.title,
                artist = task.track.artist,
                album = task.track.album,
                track = (task.track.orderNo ?: task.track.episode)?.toString(),
                cover = cover,
            )
        } else {
            // No tag fields, but the cover still needs a container to live in.
            AudioTranscoder.Tags("", "", "", null, cover)
        }
        AudioTranscoder.toMp3(
            source = source,
            target = target,
            bitrateKbps = shape.mp3Bitrate,
            tags = tags,
        )
        source.delete()
        return target.absolutePath
    }

    /** Downloads a cover image for embedding; null when unavailable or too large. */
    private fun fetchCover(url: String): ByteArray? = runCatching {
        val request = Request.Builder().url(url).build()
        http.newCall(request).execute().use { response ->
            if (!response.isSuccessful) return@use null
            val body = response.body ?: return@use null
            if (body.contentLength() > MAX_COVER_BYTES) return@use null
            body.bytes().takeIf { it.size in 1..MAX_COVER_BYTES }
        }
    }.getOrNull()

    /** Streams one episode to disk and answers with the finished path. */
    private suspend fun fetch(task: DownloadTask): String = withContext(Dispatchers.IO) {
        val qualityOverride = task.requestQuality?.takeIf { it != "null" && it.isNotBlank() }
        val resolved = resolve(task.track, qualityOverride ?: quality(), task.accountIdentity)
        // The container only becomes known from the URL, and the player shows
        // the file's name in logs; keep the extension honest.
        val file = fileFor(task.track, resolved.url)
        file.parentFile?.mkdirs()
        if (file.absolutePath != task.path) update(task.id) { it.copy(path = file.absolutePath) }
        val have = if (file.isFile) file.length() else 0L
        val request = Request.Builder()
            .url(resolved.url)
            .apply {
                resolved.headers.forEach { (key, value) -> header(key, value) }
                if (have > 0) header("Range", "bytes=$have-")
            }
            .build()
        http.newCall(request).execute().use { response ->
            if (response.code == 416) return@use file.absolutePath
            if (!response.isSuccessful) throw IOException("HTTP ${response.code}")
            val body = response.body ?: throw IOException("响应体为空")
            val length = body.contentLength()
            val total = if (length > 0) length + have else 0L
            if (total > 0) update(task.id) { it.copy(total = total, quality = resolved.actualQuality) }
            body.byteStream().use { input ->
                file.outputStream().use { output ->
                    // Appending keeps a resumed download's earlier bytes.
                    if (have > 0) output.channel.position(have)
                    val buffer = ByteArray(64 * 1024)
                    var written = have
                    var lastPublish = 0L
                    while (true) {
                        val read = input.read(buffer)
                        if (read < 0) break
                        if (_tasks.value.firstOrNull { it.id == task.id }?.state != DownloadState.RUNNING) break
                        output.write(buffer, 0, read)
                        written += read
                        val now = System.currentTimeMillis()
                        if (now - lastPublish > 400) {
                            lastPublish = now
                            update(task.id) { it.copy(received = written) }
                        }
                    }
                    output.flush()
                }
            }
        }
        file.absolutePath
    }

    // ------------------------------------------------------------- internals

    /** The SAF album folder document, creating it on demand. */
    private fun safAlbumDir(track: Track, create: Boolean = true): DocumentFile? {
        val tree = options().safTree.ifEmpty { return null }
        val root = runCatching { DocumentFile.fromTreeUri(appContext, Uri.parse(tree)) }.getOrNull()
            ?: return null
        val album = if (options().albumFolder) DownloadOptions.folderName(track) else null
        if (album.isNullOrEmpty()) return root
        return root.findFile(album)?.takeIf { it.isDirectory }
            ?: (if (create) root.createDirectory(album) else null)
    }

    /** The destination document under the SAF tree, creating folders on demand. */
    private fun safTarget(task: DownloadTask, fileName: String, create: Boolean = true): DocumentFile? {
        val dir = safAlbumDir(task.track, create) ?: return null
        return dir.findFile(fileName) ?: (if (create) dir.createFile("audio/*", fileName) else null)
    }

    /** Writes cover.jpg / metadata.json into the album's real destination folder. */
    private suspend fun writeAlbumSidecars(taskId: String) {
        val shape = options()
        if (!shape.albumFolder || (!shape.downloadCover && !shape.absMetadata)) return
        val task = _tasks.value.firstOrNull { it.id == taskId } ?: return
        if (task.state != DownloadState.DONE) return
        val folderName = DownloadOptions.folderName(task.track) ?: return
        val useSaf = shape.safTree.isNotEmpty()
        val localDir = if (useSaf) null else File(directory(), folderName).apply { mkdirs() }
        val safDir = if (useSaf) safAlbumDir(task.track, create = true) else null
        val album = cachedAlbumInfo(task.track.albumKey)

        synchronized(sidecarLock) {
            if (shape.downloadCover) {
                val existingLocal = localDir?.let { File(it, AlbumSidecar.COVER_FILE) }?.takeIf { it.isFile && it.length() > 0 }
                val existingSaf = safDir?.findFile(AlbumSidecar.COVER_FILE)?.takeIf { it.isFile && (it.length() ?: 0L) > 0L }
                if (existingLocal == null && existingSaf == null) {
                    val url = AlbumSidecar.coverUrlOf(album, task.track)
                    if (url != null) {
                        val bytes = runCatching {
                            http.newCall(Request.Builder().url(url).build()).execute().use { resp ->
                                if (!resp.isSuccessful) null else resp.body?.bytes()
                            }
                        }.getOrNull()
                        val jpg = bytes?.let(AlbumSidecar::toJpegBytes)
                        if (jpg != null) {
                            if (localDir != null) {
                                File(localDir, AlbumSidecar.COVER_FILE).writeBytes(jpg)
                            } else if (safDir != null) {
                                val target = safDir.createFile("image/jpeg", AlbumSidecar.COVER_FILE)
                                if (target != null) {
                                    appContext.contentResolver.openOutputStream(target.uri, "wt")?.use { out -> out.write(jpg) }
                                }
                            }
                            AppLog.i("download", "cover.jpg saved for $folderName")
                        }
                    }
                }
            }
            if (shape.absMetadata) {
                val content = AlbumSidecar.metadataJson(album, task.track)
                if (localDir != null) {
                    File(localDir, AlbumSidecar.METADATA_FILE).writeText(content, Charsets.UTF_8)
                } else if (safDir != null) {
                    val existing = safDir.findFile(AlbumSidecar.METADATA_FILE)
                    val target = existing ?: safDir.createFile("application/json", AlbumSidecar.METADATA_FILE)
                    if (target != null) {
                        if (target.name != AlbumSidecar.METADATA_FILE) {
                            runCatching {
                                android.provider.DocumentsContract.renameDocument(
                                    appContext.contentResolver,
                                    target.uri,
                                    AlbumSidecar.METADATA_FILE,
                                )
                            }
                        }
                        appContext.contentResolver.openOutputStream(target.uri, "wt")?.use { out ->
                            out.write(content.toByteArray(Charsets.UTF_8))
                        }
                    }
                }
            }
        }
    }

    private suspend fun cachedAlbumInfo(albumKey: String): Album? {
        if (albumKey.isEmpty()) return null
        albumInfoCache[albumKey]?.let { return it }
        val fetched = runCatching { albumInfo(albumKey) }.getOrNull() ?: return null
        albumInfoCache[albumKey] = fetched
        return fetched
    }

    /**
     * Moves a finished file into the user-picked SAF folder.
     *
     * On success the local copy is deleted, so the chosen folder is the only
     * place the episode lives. Returns the content URI, or null (leaving the
     * local file intact) when there is no tree or the copy failed.
     */
    private fun exportToSaf(taskId: String, path: String): String? {
        val task = _tasks.value.firstOrNull { it.id == taskId } ?: return null
        val file = File(path)
        if (!file.isFile) return null
        try {
            val target = safTarget(task, file.name) ?: return null
            appContext.contentResolver.openOutputStream(target.uri, "wt")?.use { output ->
                file.inputStream().use { input -> input.copyTo(output) }
            }
            // Verify before deleting the only other copy.
            val copied = DocumentFile.fromSingleUri(appContext, target.uri)?.length() ?: -1L
            if (copied == file.length()) {
                file.delete()
                AppLog.i("download", "saf moved ${taskId} -> ${target.name}")
                return target.uri.toString()
            }
            AppLog.w("download", "saf export size mismatch ${taskId}: $copied vs ${file.length()}")
            return null
        } catch (error: Exception) {
            AppLog.w("download", "saf export failed ${taskId}: ${error.message}")
            return null
        }
    }

    /** Removes the mirrored copy in the user-picked SAF folder, when there is one. */
    private fun deleteSafCopy(task: DownloadTask, path: String) {
        if (options().safTree.isEmpty()) return
        if (path.startsWith("content://")) return
        runCatching { safTarget(task, File(path).name, create = false)?.delete() }
    }

    private fun fileFor(track: Track, url: String? = null): File {
        val base = directory().apply { mkdirs() }
        val shape = options()
        val folder = if (shape.albumFolder) DownloadOptions.folderName(track) else null
        val target = if (folder != null) File(base, folder).apply { mkdirs() } else base
        val fromUrl = url
            ?.substringBefore('?')
            ?.substringAfterLast('.', "")
            ?.lowercase()
            ?.takeIf { it in AUDIO_EXTENSIONS }
        val extension = fromUrl
            ?: track.raw["ext"]?.toString()?.takeIf { it in AUDIO_EXTENSIONS }
            ?: "m4a"
        val name = DownloadOptions.render(track, shape.nameTemplate)
        return File(target, "$name.$extension")
    }

    private fun update(id: String, change: (DownloadTask) -> DownloadTask) {
        _tasks.update { list -> list.map { if (it.id == id) change(it) else it } }
    }

    private fun load(): List<DownloadTask> {
        val array = store.state().optJSONArray("downloads") ?: return emptyList()
        return (0 until array.length()).mapNotNull { index ->
            array.optJSONObject(index)?.let(DownloadTask::fromJson)
        }.map {
            // A fresh process runs nothing, so stale running or queued rows become paused.
            if (it.state == DownloadState.RUNNING || it.state == DownloadState.QUEUED) {
                it.copy(state = DownloadState.PAUSED)
            } else {
                it
            }
        }
    }

    private fun persist() {
        runCatching {
            val array = JSONArray()
            _tasks.value.forEach { array.put(it.toJson()) }
            store.transaction { state -> state.put("downloads", array) }
        }
    }

    companion object {
        /** Containers the service actually serves; anything else is ignored. */
        private val AUDIO_EXTENSIONS = setOf("mp3", "m4a", "aac", "flac")

        /** Transfers allowed at once; the settings page caps the choice here. */
        const val MAX_PARALLEL = 3

        /** Cover art is only decoration; never pull more than this into memory. */
        private const val MAX_COVER_BYTES = 5 * 1024 * 1024
    }

    private fun describe(error: Throwable?): String = when (error) {
        null -> "下载失败"
        is XmlyException -> error.message
        else -> error.message ?: "下载失败"
    }
}
