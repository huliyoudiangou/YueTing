package com.makizhang.yueting.data

import android.content.Context
import android.util.Log
import java.io.File
import java.io.FileOutputStream
import java.text.SimpleDateFormat
import java.util.ArrayDeque
import java.util.Date
import java.util.Locale

/**
 * Diagnostic log shown under 设置 › 开发 › 运行日志.
 *
 * Kept deliberately small and boring: a bounded in-memory tail for the on-screen
 * viewer, one append-only text file per process session for export, and a mirror
 * on logcat (`YueTingLog`) so `adb logcat -s YueTingLog` works without opening
 * the app. Everything written here goes through [sanitize] first: cookies,
 * tokens, signatures and ticket headers must never reach a log file.
 *
 * Logging must never break playback, so every I/O or format failure is swallowed.
 */
object AppLog {
    enum class Level(val tag: String, val logcatPriority: Int) {
        Debug("D", Log.DEBUG),
        Info("I", Log.INFO),
        Warn("W", Log.WARN),
        Error("E", Log.ERROR),
    }

    data class Entry(
        val timeMs: Long,
        val level: Level,
        val category: String,
        val message: String,
    ) {
        fun text(): String = "${formatTime(timeMs)} ${level.tag}/$category $message"
    }

    private const val MAX_ENTRIES = 1500
    private const val MAX_FILE_BYTES = 1L * 1024 * 1024
    private const val MAX_FILES = 4
    private const val LOGCAT_TAG = "YueTingLog"
    private const val EXPORT_LIMIT = 2 * 1024 * 1024

    private val lock = Any()
    private val entries = ArrayDeque<Entry>()
    private var directory: File? = null
    private var file: File? = null
    private var fileBytes = 0L
    private var initialized = false
    private var mirrorToLogcat = false
    private var maxFileBytes = MAX_FILE_BYTES
    private var dropped = 0

    fun init(context: Context) {
        init(File(context.filesDir, "logs"), mirror = true)
    }

    internal fun init(directory: File, mirror: Boolean, maxFileBytes: Long = MAX_FILE_BYTES) {
        synchronized(lock) {
            this.directory = directory
            this.maxFileBytes = maxFileBytes.coerceAtLeast(4096L)
            mirrorToLogcat = mirror
            initialized = true
            entries.clear()
            dropped = 0
            runCatching { directory.mkdirs() }
            pruneLocked()
            openFileLocked()
        }
    }

    fun d(category: String, message: String) = log(Level.Debug, category, message, null)
    fun i(category: String, message: String) = log(Level.Info, category, message, null)
    fun w(category: String, message: String) = log(Level.Warn, category, message, null)

    fun e(category: String, message: String, error: Throwable? = null) =
        log(Level.Error, category, message, error)

    private fun log(level: Level, category: String, message: String, error: Throwable?) {
        val suffix = error?.let { " [${it.javaClass.simpleName}: ${it.message.orEmpty()}]" }.orEmpty()
        val entry = Entry(
            timeMs = System.currentTimeMillis(),
            level = level,
            category = category,
            message = sanitize(message + suffix),
        )
        synchronized(lock) {
            entries.addLast(entry)
            while (entries.size > MAX_ENTRIES) {
                entries.removeFirst()
                dropped++
            }
            writeLocked(entry.text())
        }
        if (mirrorToLogcat) {
            runCatching { Log.println(level.logcatPriority, LOGCAT_TAG, "[$category] ${entry.message}") }
        }
    }

    /** Recent entries, oldest first. */
    fun recent(limit: Int = 500): List<Entry> = synchronized(lock) {
        if (limit <= 0) return emptyList()
        val list = entries.toList()
        if (list.size <= limit) list else list.subList(list.size - limit, list.size)
    }

    /** Current session kept in memory; entries dropped from the tail are counted. */
    fun count(): Int = synchronized(lock) { entries.size }

    fun droppedCount(): Int = synchronized(lock) { dropped }

    /** Every retained log line, oldest file first; bounded so export stays fast. */
    fun exportText(): String {
        val text = synchronized(lock) {
            val dir = directory
            val files = dir?.listFiles { item -> item.isFile && item.name.startsWith(FILE_PREFIX) }
                ?.sortedBy { it.name } ?: emptyList()
            if (files.isEmpty()) {
                entries.joinToString("\n") { it.text() }
            } else {
                buildString {
                    for (item in files) {
                        runCatching { append(item.readText()) }.onFailure { appendLine("# 无法读取 ${item.name}") }
                        if (length > 0 && last() != '\n') appendLine()
                    }
                }
            }
        }
        return if (text.length <= EXPORT_LIMIT) text else text.substring(text.length - EXPORT_LIMIT)
    }

    /** Deletes every retained log file and restarts the in-memory tail. */
    fun clear() {
        synchronized(lock) {
            entries.clear()
            dropped = 0
            directory?.listFiles { item -> item.isFile && item.name.startsWith(FILE_PREFIX) }
                ?.forEach { runCatching { it.delete() } }
            file = null
            fileBytes = 0L
            openFileLocked()
        }
    }

    fun directoryPath(): String = synchronized(lock) { directory?.absolutePath.orEmpty() }

    fun currentFilePath(): String = synchronized(lock) { file?.absolutePath.orEmpty() }

    fun totalBytes(): Long = synchronized(lock) {
        directory?.listFiles { item -> item.isFile && item.name.startsWith(FILE_PREFIX) }
            ?.sumOf { it.length() } ?: 0L
    }

    fun fileCount(): Int = synchronized(lock) {
        directory?.listFiles { item -> item.isFile && item.name.startsWith(FILE_PREFIX) }?.size ?: 0
    }

    /**
     * Removes credentials from a message before it is stored.
     *
     * Callers are expected not to pass secrets at all; this is the second line
     * of defence for error strings that embed a URL or header value.
     */
    fun sanitize(value: String): String {
        var text = value
        text = Regex("1&_token=[^;\\s\"']+").replace(text, "1&_token=***")
        text = Regex("1&_device=[^;\\s\"']+").replace(text, "1&_device=***")
        text = Regex("(?i)(signature|x-tk|cookie)=([^&;\\s\"']+)").replace(text, "$1=***")
        text = Regex("(?i)\\btoken=([^&;\\s\"']+)").replace(text, "token=***")
        return text
    }

    /** For diagnostics only; resets the singleton between tests. */
    internal fun resetForTest() {
        synchronized(lock) {
            entries.clear()
            dropped = 0
            directory = null
            file = null
            fileBytes = 0L
            initialized = false
            mirrorToLogcat = false
            maxFileBytes = MAX_FILE_BYTES
        }
    }

    private fun writeLocked(line: String) {
        val bytes = (line + "\n").toByteArray()
        val dir = directory ?: return
        runCatching {
            if (!initialized) return
            if (file == null || fileBytes + bytes.size > maxFileBytes) {
                pruneLocked()
                openFileLocked()
            }
            val current = file ?: return
            FileOutputStream(current, true).use { it.write(bytes) }
            fileBytes += bytes.size
        }
    }

    private fun openFileLocked() {
        val dir = directory ?: return
        val stamp = System.currentTimeMillis()
        var created = File(dir, "$FILE_PREFIX$stamp.log")
        var suffix = 1
        // Two rotations can happen inside the same millisecond on fast devices;
        // a distinct name keeps the newest file from being truncated/reused.
        while (created.exists()) {
            created = File(dir, "$FILE_PREFIX$stamp-$suffix.log")
            suffix++
        }
        runCatching { created.parentFile?.mkdirs() }
        file = created
        fileBytes = runCatching { created.length() }.getOrDefault(0L)
    }

    private fun pruneLocked() {
        val dir = directory ?: return
        val files = dir.listFiles { item -> item.isFile && item.name.startsWith(FILE_PREFIX) }
            ?.sortedByDescending { it.name } ?: return
        files.drop(MAX_FILES - 1).forEach { runCatching { it.delete() } }
    }

    private fun formatTime(ms: Long): String =
        SimpleDateFormat("MM-dd HH:mm:ss.SSS", Locale.US).format(Date(ms))

    private const val FILE_PREFIX = "yueting-"
}
