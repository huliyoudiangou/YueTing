package com.makizhang.yueting.ui

import android.content.Context
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap
import com.makizhang.yueting.api.AlbumSkipSegment
import com.makizhang.yueting.api.XmlyExperience
import com.makizhang.yueting.api.XmlyHistory
import com.makizhang.yueting.api.XmlyLogin
import com.makizhang.yueting.data.AccountSummary
import com.makizhang.yueting.data.AppContainer
import com.makizhang.yueting.data.AppLog
import com.makizhang.yueting.model.Album
import com.makizhang.yueting.model.AlbumPage
import com.makizhang.yueting.model.FavoritePage
import com.makizhang.yueting.model.HistoryRecord
import com.makizhang.yueting.model.HomeAlbumStats
import com.makizhang.yueting.model.HomeCategoryGroup
import com.makizhang.yueting.model.HomeChannel
import com.makizhang.yueting.model.HomeSection
import com.makizhang.yueting.model.HomeTab
import com.makizhang.yueting.model.SearchPage
import com.makizhang.yueting.model.SubscriptionItem
import com.makizhang.yueting.model.SubscriptionPage
import com.makizhang.yueting.model.Track
import com.makizhang.yueting.model.UpdateItem
import com.makizhang.yueting.model.UpdatePage
import com.makizhang.yueting.model.xmlyIdentifier
import com.makizhang.yueting.model.XmlyException
import com.makizhang.yueting.model.episodeHint
import com.makizhang.yueting.player.EffectBus
import com.makizhang.yueting.player.EffectPreset
import com.makizhang.yueting.player.PlaybackQueueBridge

/** Result bundle of the four independent library requests. */
private data class ListeningLoad(
    val subscriptions: Result<SubscriptionPage>,
    val updates: Result<UpdatePage>,
    val history: Result<List<HistoryRecord>>,
    val favorites: Result<FavoritePage>,
)

data class UiState(
    val signedIn: Boolean = false,
    val account: String? = null,
    val query: String = "",
    val searching: Boolean = false,
    val searchError: String? = null,
    val searchKind: String = "album",
    val tracks: List<Track> = emptyList(),
    val albums: List<Album> = emptyList(),
    /** Page the search has loaded so far; 0 before the first answer. */
    val searchPage: Int = 0,
    val searchTotal: Int = 0,
    /** Whether another result page can be requested. */
    val searchMore: Boolean = false,
    val searchLoadingMore: Boolean = false,
    val album: AlbumPage? = null,
    /** Episode window currently shown for the open album, if limited. */
    val albumRangeStart: Int? = null,
    val albumRangeEnd: Int? = null,
    val albumRangeBusy: Boolean = false,
    /** Whether the album catalogue list is shown oldest-first (true) or newest-first (false). */
    val albumAscending: Boolean = true,
    val albumLoading: Boolean = false,
    /** Where this album was left off, when the cloud history knows about it. */
    val albumResume: HistoryRecord? = null,
    val albumError: String? = null,
    /** Related albums shown under the episode list. */
    val albumSimilar: List<Album> = emptyList(),
    val albumSimilarLoading: Boolean = false,
    val playing: Track? = null,
    val playingTitle: String? = null,
    val isPlaying: Boolean = false,
    /** Shows the episode recovered from disk; cleared once the player has it. */
    val restoredSession: Boolean = false,
    val durationMs: Long = 0,
    val message: String? = null,
    val channels: List<HomeChannel> = emptyList(),
    /** Channels the user removed from the header; editable in the channel sheet. */
    val hiddenChannels: List<HomeChannel> = emptyList(),
    val channelId: Int = 0,
    val tabs: List<HomeTab> = emptyList(),
    val tabId: Int? = null,
    val sections: List<HomeSection> = emptyList(),
    val homeLoading: Boolean = false,
    val homeError: String? = null,
    val categoryGroups: List<HomeCategoryGroup> = emptyList(),
    val visibleCategories: List<com.makizhang.yueting.model.HomeCategory> = emptyList(),
    val hiddenCategories: List<com.makizhang.yueting.model.HomeCategory> = emptyList(),
    val selectedCategoryId: Int = 3,
    val selectedSubcategory: String? = null,
    val categorySort: Int = 1,
    val categoryAlbums: List<Album> = emptyList(),
    val categoryAlbumStats: Map<String, HomeAlbumStats> = emptyMap(),
    val categoryPage: Int = 0,
    val categoryHasMore: Boolean = false,
    val categoryLoading: Boolean = false,
    val categoryLoadingMore: Boolean = false,
    val novelSubcategory: String? = null,
    val novelSort: Int = 1,
    val novelAlbums: List<Album> = emptyList(),
    val novelAlbumStats: Map<String, HomeAlbumStats> = emptyMap(),
    val novelPage: Int = 0,
    val novelHasMore: Boolean = false,
    val novelLoading: Boolean = false,
    val novelLoadingMore: Boolean = false,
    val rankings: List<com.makizhang.yueting.model.RankingListInfo> = emptyList(),
    val selectedRankingKey: String? = null,
    val rankingAlbums: List<Album> = emptyList(),
    val rankingAlbumStats: Map<String, HomeAlbumStats> = emptyMap(),
    val rankingTotal: Int = 0,
    val rankingPage: Int = 0,
    val rankingHasMore: Boolean = false,
    val rankingLoading: Boolean = false,
    val rankingLoadingMore: Boolean = false,
    val rankingError: String? = null,
    val subscriptions: List<SubscriptionItem> = emptyList(),
    val moreSubscriptions: Boolean = false,
    val updates: List<UpdateItem> = emptyList(),
    val moreUpdates: Boolean = false,
    val nextTimeline: Long? = null,
    val history: List<HistoryRecord> = emptyList(),
    val favorites: List<Track> = emptyList(),
    val moreFavorites: Boolean = false,
    val favoritePage: Int = 0,
    val subscriptionPage: Int = 0,
    val listeningLoading: Boolean = false,
    val listeningError: String? = null,
    val accounts: List<AccountSummary> = emptyList(),
    val autoClaim: Boolean = true,    val accountBusy: Boolean = false,
    /** Playback queue and the index of the track that is loaded. */
    val queue: List<Track> = emptyList(),
    /** The unfiltered queue, kept so a range can be re-picked. */
    val queueAll: List<Track> = emptyList(),
    /** Active slice of the queue, if the user narrowed it. */
    val queueFrom: Int? = null,
    val queueTo: Int? = null,
    val queueIndex: Int = 0,
    /** True while the whole album is being pulled into the play list. */
    val queueLoading: Boolean = false,
    val speed: Float = 1f,
    val sleepAtMillis: Long? = null,
    /** Sleep timer that fires when the current episode ends instead of on a clock. */
    val sleepAtTrackEnd: Boolean = false,
    val bookmarks: List<com.makizhang.yueting.data.Bookmark> = emptyList(),
    /** Requested audio quality (auto / m4a_128 / m4a_64 / mp3_32). */
    val quality: String = "auto",
    /** Trim points as per-thousand of each track, so they fit any episode length. */
    /** App-level playback volume, 0..1. */
    val playVolume: Float = 1f,
    /** Extra text scale on top of the system font scale. */
    val textScale: Float = 1f,
    /** Pinned player actions, stored as PlayerShortcut ids. */
    val playerShortcuts: List<String> = listOf("speed", "sleep", "skip", "danmaku"),
    /** Whether listening progress is uploaded to the cloud history. */
    val syncHistory: Boolean = true,
    /** Pause the playing episode's download when playback pauses. */
    val pauseDownloadWithPlayback: Boolean = false,
    /** Keep downloading when the sleep timer stops playback. */
    val continueDownloadAfterSleep: Boolean = false,
    /** Sound preset id, see EffectPreset. */
    val effectPreset: String = "off",
    /** Preset intensity, 0..100. */
    val effectStrength: Int = 50,
    /** Software loudness boost (+5dB soft-limited); defaults to on. */
    val volumeBoostEnabled: Boolean = true,
    /** Bitrate the current stream actually resolved to, e.g. m4a_128. */
    val playingQuality: String = "",
    /** About page: mirror choice and the update probe result. */
    val updateMirror: String = "",
    val updateChecking: Boolean = false,
    val updateResult: String? = null,
    val updateUrl: String? = null,
    /** In-app download progress 0..100, or -1 while a mirror hides the length. */
    val updateProgress: Int = -1,
    /** True once the APK is downloaded and waiting for the installer. */
    val updateReady: Boolean = false,
    /** A newer release was found on start-up; the shell offers it as a dialog. */
    val updatePrompt: Boolean = false,
    /** Version label shown in that dialog. */
    val updatePromptTag: String? = null,
    /** Release notes with markdown markers stripped, for the dialog body. */
    val updateNotes: String? = null,
    /** About page switch: probe for a new release on start-up. */
    val autoCheckUpdate: Boolean = true,
    /**
     * Positions remembered locally per album, newest first.
     *
     * The cloud history answers one row per album, so earlier places only exist
     * on this device.
     */
    val albumPositions: Map<String, List<com.makizhang.yueting.model.PlayPosition>> = emptyMap(),

    /** Chip order of the 听书 tabs; always normalised against [ListeningTabs]. */
    val listeningTabOrder: List<String> = ListeningTabs.defaultOrder,
    /** Offline episodes, mirrored from the download queue. */
    val downloads: List<com.makizhang.yueting.download.DownloadTask> = emptyList(),
    /** Episodes whose file is complete; list rows show an offline mark. */
    val downloadedIds: Set<String> = emptySet(),
    /** Albums whose future episodes download on their own. */
    val autoDownloadAlbums: Set<String> = emptySet(),
    /** Download folder/naming preferences. */
    val downloadAlbumFolder: Boolean = true,
    val downloadNameTemplate: String = com.makizhang.yueting.download.DownloadOptions.DEFAULT_TEMPLATE,
    val downloadSafTree: String = "",
    val downloadParallelism: Int = 2,
    /** `original` or `mp3`; MP3 transcodes after the transfer finishes. */
    val downloadFormat: String = com.makizhang.yueting.download.DownloadOptions.FORMAT_ORIGINAL,
    val downloadMp3Bitrate: Int = 96,
    val downloadEmbedTags: Boolean = true,
    val downloadEmbedCover: Boolean = true,
    val downloadAlbumCoverFile: Boolean = false,
    val downloadAbsMetadata: Boolean = false,
    val skipTrimEnabled: Boolean = false,
    val skipTrimMode: String = com.makizhang.yueting.player.SmartSkip.MODE_SMART,
    val introSkipSeconds: Int = com.makizhang.yueting.data.DEFAULT_SKIP_SECONDS,
    val outroSkipSeconds: Int = com.makizhang.yueting.data.DEFAULT_SKIP_SECONDS,
    /** Official Ximalaya recommended intro/outro seconds for the playing album (null if unavailable). */
    val recommendedIntroSeconds: Int? = null,
    val recommendedOutroSeconds: Int? = null,
    val recommendedAlbumId: String = "",
    val dynamicColor: Boolean = false,
    val seedColor: Int = 0xFFE57373.toInt(),
    /** Open social sheet: null closed, otherwise 关注 / 粉丝 / 订阅 / 收藏. */
    /** Anchor homepage overlay opened from a following / fans row. */
    val userPage: com.makizhang.yueting.model.UserPage? = null,
    val userLoading: Boolean = false,
    val userError: String? = null,
    val socialKind: String? = null,
    /** Episode counts for subscribed albums; the subscription feed omits them. */
    val subscriptionTotals: Map<String, Int> = emptyMap(),
    val socialUsers: List<com.makizhang.yueting.model.SocialUser> = emptyList(),
    val socialLoading: Boolean = false,
    val favoriteIds: Set<String> = emptySet(),
    /** Comments sheet for the playing track or open album ("track" / "album"). */
    val commentsOpen: Boolean = false,
    val commentsScope: String = "track",
    val commentsHot: Boolean = true,
    val commentsAlbumId: String? = null,
    val comments: List<com.makizhang.yueting.model.Comment> = emptyList(),
    val commentsLoading: Boolean = false,
    val commentsError: String? = null,
    /** Last page that loaded successfully; 0 before the first reply. */
    val commentsPage: Int = 0,
    val commentsTotal: Int = 0,
    val commentsHasMore: Boolean = false,
    /** Cover danmaku overlay for the currently playing episode. */
    val danmakuEnabled: Boolean = true,
    val danmakuComments: List<com.makizhang.yueting.model.Comment> = emptyList(),
    val danmakuTrackNumber: String = "",
    /** Raw listening-time diagnostics, shown on the developer page. */
    val diagnostics: String? = null,
)

/**
 * Episodes the album screen should show: everything, or only the selected
 * `albumRangeStart..albumRangeEnd` window.
 */
fun UiState.albumTracks(): List<com.makizhang.yueting.model.Track> {
    val page = album ?: return emptyList()
    val from = albumRangeStart ?: return page.tracks
    val to = albumRangeEnd ?: Int.MAX_VALUE
    return page.tracks.filterIndexed { index, track ->
        (track.orderNo ?: (index + 1)) in from..to
    }
}

/** Playback speed bounds, shared by the player sheet and the stored setting. */
const val MIN_SPEED = 0.5f
const val MAX_SPEED = 3f
const val SPEED_STEP = 0.05f

/** Ticker steps between two disk saves of the listening meter (500 ms each). */
private const val METER_TICKS = 30

/**
 * Clamps a speed to the supported range and snaps it to the sheet's step, so a
 * value restored from storage can never differ from what the slider shows.
 */
fun normalizeSpeed(raw: Float): Float {
    if (!raw.isFinite()) return 1f
    val clamped = raw.coerceIn(MIN_SPEED, MAX_SPEED)
    val snapped = kotlin.math.round(clamped / SPEED_STEP) * SPEED_STEP
    return snapped.coerceIn(MIN_SPEED, MAX_SPEED)
}

class MainViewModel(private val context: Context, private val container: AppContainer) : ViewModel() {
    private var ticker: Job? = null
    private val playback = container.playback
    private val login = XmlyLogin(deviceOverride = container.deviceId)

    /**
     * Bumped on every play request. A slow resolve from an earlier tap must not
     * start over the track the user picked afterwards.
     */
    private var playRequest = 0
    /** True while a track URL is being resolved before the player starts it. */
    private var resolvingPlayRequest = false
    /** Background album pagination job for the active queue. */
    private var extendQueueJob: Job? = null
    /** Album whose episodes are being pulled into the play list. */
    private var queueAlbumId: String? = null
    /** Episode count of that album once the first page reported it. */
    private var queueAlbumTotal = 0
    /** Tracks the episode that already triggered manual outro skip to avoid repeats. */
    private var outroSkippedTrackId: String? = null
    private val skipSegmentCache = ConcurrentHashMap<String, AlbumSkipSegment>()
    private val skipSegmentMissing = ConcurrentHashMap.newKeySet<String>()
    /** Guards the automatic recovery so a dead stream cannot loop for ever. */
    private var recoverTrack: String? = null
    private var recoverAttempts = 0

    /**
     * Retries the automatic next episode when its resolve failed.
     *
     * The service only advances on its own when no view model is left, so a
     * network blip at a track boundary used to end the session silently: the
     * player sat at STATE_ENDED and nothing asked it for the next episode.
     */
    private var autoAdvanceJob: Job? = null
    private var autoAdvanceRetries = 0

    /** One metering pass at a time; each one may write to disk. */
    private var meterJob: Job? = null

    /**
     * True when the loaded media cannot be trusted any more: a resolve failed,
     * the account changed, or the recovery budget ran out. The next play then
     * resolves the episode again instead of toggling the stale item.
     */
    private var playbackNeedsResolve = false

    /**
     * Episode that failed with an account error, waiting for the user to log in.
     *
     * After a successful sign-in the same episode is retried automatically, so
     * the user does not have to reopen the book to escape the failed queue item.
     */
    private var pendingAuthTrackId: String? = null
    private var pendingAuthPositionMs = 0L

    private var sessionTrack: Track? = null
    private var sessionStartedAt = 0L

    /**
     * Account that started the current session. Progress must be reported to the
     * account that consumed the listening time, not to whatever is active later.
     */
    private var sessionIdentity: String? = null

    private val initialAccounts = container.accounts()

    private val _state = MutableStateFlow(
        UiState(
            // Any stored account counts as signed in; the active one may be unset
            // after a partial import and must not look like a logout.
            signedIn = initialAccounts.isNotEmpty(),
            albumAscending = container.catalogueAscending(),
            account = container.activeAccount ?: initialAccounts.firstOrNull()?.identity,
            accounts = initialAccounts,
            autoClaim = container.autoClaim(),
            bookmarks = container.bookmarks(),
            quality = container.playbackQuality(),
            playVolume = container.playVolume(),
            textScale = container.textScale(),
            playerShortcuts = normalizeShortcuts(
                container.playerShortcuts() ?: PlayerShortcut.default.map { it.id },
            ),
            syncHistory = container.syncHistory(),
            pauseDownloadWithPlayback = container.pauseDownloadWithPlayback(),
            continueDownloadAfterSleep = container.continueDownloadAfterSleep(),
            speed = normalizeSpeed(container.playSpeed()),
            effectPreset = container.effectPreset(),
            effectStrength = container.effectStrength(),
            volumeBoostEnabled = container.volumeBoostEnabled(),
            updateMirror = container.updateMirror(),
            autoCheckUpdate = container.autoCheckUpdate(),
            listeningTabOrder = ListeningTabs.normalize(container.listeningTabOrder()),
            skipTrimEnabled = container.skipTrimEnabled(),
            skipTrimMode = container.skipTrimMode(),
            introSkipSeconds = container.introSkipSeconds(),
            outroSkipSeconds = container.outroSkipSeconds(),
            danmakuEnabled = container.danmakuEnabled(),
            dynamicColor = container.dynamicColor(),
            seedColor = container.seedColor(),
            autoDownloadAlbums = container.activeAccount
                ?.let { identity -> runCatching { container.autoDownloads.albums(identity) }.getOrDefault(emptySet()) }
                ?: emptySet(),
            downloadAlbumFolder = container.downloadOptions().albumFolder,
            downloadNameTemplate = container.downloadOptions().nameTemplate,
            downloadSafTree = container.downloadOptions().safTree,
            downloadParallelism = container.downloadOptions().parallelism,
            downloadFormat = container.downloadOptions().format,
            downloadMp3Bitrate = container.downloadOptions().mp3Bitrate,
            downloadEmbedTags = container.downloadOptions().embedTags,
            downloadEmbedCover = container.downloadOptions().embedCover,
            downloadAlbumCoverFile = container.downloadOptions().downloadCover,
            downloadAbsMetadata = container.downloadOptions().absMetadata,
        ),
    )
    val state: StateFlow<UiState> = _state.asStateFlow()

    /**
     * Playback position, published at the tick rate.
     *
     * It sits outside [UiState] on purpose: the ticker runs twice a second while
     * audio plays, and copying the whole UI state that often invalidated every
     * screen that receives it, including the home feed.
     */
    /** Set for the whole request so two entry points cannot check at once. */
    private var updateCheckInFlight = false

    /**
     * Tag the user waved away in this process.
     *
     * Entering the app asks again, but re-opening the same dialog the user just
     * dismissed is noise; a new release, or a fresh process, asks again.
     */
    private var suppressedUpdateTag: String? = null

    private val _position = MutableStateFlow(0L)
    val positionMs: StateFlow<Long> = _position.asStateFlow()

    private val danmakuCache = LinkedHashMap<String, List<com.makizhang.yueting.model.Comment>>()
    private var danmakuJob: Job? = null

    init {
        // Hand the stored preset to the service before anything plays.
        EffectBus.publish(
            EffectPreset.of(container.effectPreset()),
            container.effectStrength(),
        )
        com.makizhang.yueting.player.VolumeBoostBus.publish(container.volumeBoostEnabled())
        restoreSession()
        // The service owns the player; mirror its state into the UI model.
        viewModelScope.launch {
            playback.error.collect { failure ->
                if (failure != null) recoverPlayback(failure)
            }
        }
        viewModelScope.launch {
            playback.state.collect { player ->
                _state.update { previous ->
                    // The player is empty on a cold start, so its own events
                    // would wipe the restored bar a frame after it appeared.
                    val restored = previous.restoredSession && !playback.hasMedia()
                    previous.copy(
                        playingTitle = player.title ?: previous.playingTitle.takeIf { restored },
                        isPlaying = player.playing,
                        durationMs = when {
                            player.durationMs > 0 -> player.durationMs
                            player.active -> 0
                            else -> previous.durationMs
                        },
                    )
                }
                publishPosition()
                if (player.playing) {
                    playbackRecovered()
                    startTicker()
                } else {
                    ticker?.cancel()
                }
            }
        }
        // The notification and Bluetooth controls live in the service, which owns
        // no queue: episode changes have to come back through the bridge.
        viewModelScope.launch {
            PlaybackQueueBridge.commands.collect { command ->
                when (command) {
                    PlaybackQueueBridge.Command.Next -> next()
                    PlaybackQueueBridge.Command.Previous -> previous()
                }
            }
        }
        // A track that runs to its end stops the player; roll on to the queue's
        // next episode instead of stopping silently. Collect both the in-process
        // service signal (reliable while locked) and the controller fallback.
        viewModelScope.launch { playback.ended.collect { mediaId -> onTrackEnded(mediaId) } }
        viewModelScope.launch { PlaybackQueueBridge.ended.collect { mediaId -> onTrackEnded(mediaId) } }
        viewModelScope.launch {
            container.downloads.tasks.collect { tasks ->
                _state.update {
                    it.copy(
                        downloads = tasks,
                        downloadedIds = tasks
                            .filter { task -> task.state == com.makizhang.yueting.download.DownloadState.DONE }
                            .map { task -> task.id }
                            .toSet(),
                    )
                }
            }
        }
        viewModelScope.launch { autoClaimLoop() }
        refreshPositions()
        // Silent, at most twice a day: the shell turns a hit into a dialog.
        // Foregrounding asks again, so a warm process cannot skip a release.
        autoCheckUpdateSoon()
        if (initialAccounts.isNotEmpty()) syncProfiles()
    }

    // -------------------------------------------------------------------- home

    private var categorySeq = 0L
    private var novelSeq = 0L

    fun loadHome() {
        _state.update { it.copy(homeLoading = true, homeError = null) }
        viewModelScope.launch {
            try {
                val experience = withContext(Dispatchers.IO) {
                    container.resetConnections()
                    XmlyExperience(container.client(container.activeAccount))
                }
                val channels = withContext(Dispatchers.IO) { experience.channels() }
                if (channels.isEmpty()) throw XmlyException("invalid_home", "首页频道为空")
                val (visible, hidden) = splitChannels(channels)
                val currentChannel = _state.value.channelId
                // The ranking feed is its own top-level section now, so the home
                // channel must always be one of the server channels.
                val selected = currentChannel.takeIf { id -> visible.any { it.pageId == id } }
                    ?: visible.first().pageId
                _state.update {
                    it.copy(channels = visible, hiddenChannels = hidden, channelId = selected)
                }
                loadChannel(experience, selected, null)
                loadCategoriesAndFirstPage(experience)
                // Preload the ranking lists for the 排行 section.
                ensureRankings(false)
            } catch (error: Exception) {
                _state.update { it.copy(homeLoading = false, homeError = describe(error)) }
            }
        }
    }

    /**
     * Applies the stored order/hidden lists to the freshly fetched channels.
     * A channel the server dropped is simply ignored, and hiding everything is
     * treated as "show all" so the header can never end up empty.
     */
    private fun splitChannels(all: List<HomeChannel>): Pair<List<HomeChannel>, List<HomeChannel>> {
        val (order, hidden) = container.channelPreferences()
        val byId = all.associateBy { it.pageId }
        val ordered = order.mapNotNull { byId[it] } + all.filter { it.pageId !in order }
        val visible = ordered.filter { it.pageId !in hidden }
        if (visible.isEmpty()) return ordered to emptyList()
        return visible to ordered.filter { it.pageId in hidden }
    }

    private fun persistChannelLayout(visible: List<HomeChannel>, hidden: List<HomeChannel>) {
        runCatching {
            container.setChannelPreferences(
                order = (visible + hidden).map { it.pageId },
                hidden = hidden.map { it.pageId }.toSet(),
            )
        }
    }

    /** Moves a header channel by [delta] slots (-1 left, +1 right). */
    fun moveChannel(pageId: Int, delta: Int) {
        val current = _state.value
        val list = current.channels.toMutableList()
        val index = list.indexOfFirst { it.pageId == pageId }
        val target = index + delta
        if (index < 0 || target !in list.indices) return
        list.add(target, list.removeAt(index))
        persistChannelLayout(list, current.hiddenChannels)
        _state.update { it.copy(channels = list) }
    }

    /** Removes a channel from the header; the last one cannot be removed. */
    fun hideChannel(pageId: Int) {
        val current = _state.value
        if (current.channels.size <= 1) {
            _state.update { it.copy(message = "至少保留一个频道") }
            return
        }
        val channel = current.channels.firstOrNull { it.pageId == pageId } ?: return
        val visible = current.channels - channel
        val hidden = current.hiddenChannels + channel
        persistChannelLayout(visible, hidden)
        _state.update { it.copy(channels = visible, hiddenChannels = hidden) }
        if (current.channelId == pageId) selectChannel(visible.first().pageId)
    }

    fun showChannel(pageId: Int) {
        val current = _state.value
        val channel = current.hiddenChannels.firstOrNull { it.pageId == pageId } ?: return
        val hidden = current.hiddenChannels - channel
        val visible = current.channels + channel
        persistChannelLayout(visible, hidden)
        _state.update { it.copy(channels = visible, hiddenChannels = hidden) }
    }

    /** Drops the stored customisation and restores the server order. */
    fun resetChannels() {
        runCatching { container.setChannelPreferences(emptyList(), emptySet()) }
        loadHome()
    }

    fun selectChannel(pageId: Int) {
        if (_state.value.channelId == pageId) return
        if (pageId == com.makizhang.yueting.model.RANKING_CHANNEL_ID) {
            _state.update {
                it.copy(
                    channelId = pageId,
                    homeLoading = false,
                    homeError = null,
                    tabs = emptyList(),
                    tabId = null,
                )
            }
            if (_state.value.rankings.isEmpty() || _state.value.rankingAlbums.isEmpty()) {
                viewModelScope.launch {
                    val experience = withContext(Dispatchers.IO) {
                        XmlyExperience(container.client(container.activeAccount))
                    }
                    loadRankings(experience, force = false)
                }
            }
            return
        }
        _state.update {
            it.copy(channelId = pageId, homeLoading = true, homeError = null, sections = emptyList(), tabId = null)
        }
        viewModelScope.launch {
            runCatching {
                val experience = withContext(Dispatchers.IO) {
                    XmlyExperience(container.client(container.activeAccount))
                }
                loadChannel(experience, pageId, null)
            }.onFailure { error ->
                _state.update { it.copy(homeLoading = false, homeError = describe(error)) }
            }
        }
    }

    /**
     * Loads the ranking feed for the top-level 排行 section.
     *
     * Ranking data used to be tied to a pseudo channel; now the section can be
     * opened at any time, so it asks for the lists lazily and reuses what is
     * already loaded unless [force] is requested by a refresh.
     */
    fun ensureRankings(force: Boolean = false) {
        val current = _state.value
        if (!force && current.rankings.isNotEmpty() && current.rankingAlbums.isNotEmpty()) return
        if (current.rankingLoading) return
        viewModelScope.launch {
            val experience = withContext(Dispatchers.IO) {
                XmlyExperience(container.client(container.activeAccount))
            }
            loadRankings(experience, force)
        }
    }

    private suspend fun loadRankings(experience: XmlyExperience, force: Boolean) {
        _state.update { it.copy(rankingLoading = true, rankingError = null, homeLoading = false) }
        try {
            val lists = if (!force && _state.value.rankings.isNotEmpty()) {
                _state.value.rankings
            } else {
                withContext(Dispatchers.IO) { experience.rankingLists() }
            }
            if (lists.isEmpty()) {
                _state.update { it.copy(rankingLoading = false, rankingError = "暂无可用榜单") }
                return
            }
            val selected = _state.value.selectedRankingKey
                ?.let { key -> lists.firstOrNull { it.key == key } }
                ?: lists.first()
            val page = withContext(Dispatchers.IO) {
                experience.rankingAlbums(selected, page = 1)
            }
            _state.update {
                it.copy(
                    rankings = lists,
                    selectedRankingKey = selected.key,
                    rankingAlbums = page.albums,
                    rankingAlbumStats = page.stats,
                    rankingTotal = page.total,
                    rankingPage = 1,
                    rankingHasMore = page.hasMore,
                    rankingLoading = false,
                    rankingLoadingMore = false,
                    rankingError = null,
                )
            }
        } catch (error: Exception) {
            _state.update {
                it.copy(
                    rankingLoading = false,
                    rankingLoadingMore = false,
                    rankingError = describe(error),
                )
            }
        }
    }

    fun selectRanking(key: String) {
        val current = _state.value
        val target = current.rankings.firstOrNull { it.key == key } ?: return
        if (current.selectedRankingKey == key && current.rankingAlbums.isNotEmpty()) return
        _state.update {
            it.copy(
                selectedRankingKey = key,
                rankingAlbums = emptyList(),
                rankingAlbumStats = emptyMap(),
                rankingTotal = 0,
                rankingPage = 0,
                rankingHasMore = false,
                rankingLoading = true,
                rankingLoadingMore = false,
                rankingError = null,
            )
        }
        viewModelScope.launch {
            try {
                val page = withContext(Dispatchers.IO) {
                    XmlyExperience(container.client(container.activeAccount))
                        .rankingAlbums(target, page = 1)
                }
                if (_state.value.selectedRankingKey != key) return@launch
                _state.update {
                    it.copy(
                        rankingAlbums = page.albums,
                        rankingAlbumStats = page.stats,
                        rankingTotal = page.total,
                        rankingPage = 1,
                        rankingHasMore = page.hasMore,
                        rankingLoading = false,
                    )
                }
            } catch (error: Exception) {
                if (_state.value.selectedRankingKey != key) return@launch
                _state.update {
                    it.copy(rankingLoading = false, rankingError = describe(error))
                }
            }
        }
    }

    fun loadMoreRankingAlbums() {
        val current = _state.value
        if (current.rankingLoading || current.rankingLoadingMore || !current.rankingHasMore) return
        val key = current.selectedRankingKey ?: return
        val target = current.rankings.firstOrNull { it.key == key } ?: return
        val nextPage = current.rankingPage + 1
        _state.update { it.copy(rankingLoadingMore = true) }
        viewModelScope.launch {
            try {
                val page = withContext(Dispatchers.IO) {
                    XmlyExperience(container.client(container.activeAccount))
                        .rankingAlbums(target, page = nextPage)
                }
                if (_state.value.selectedRankingKey != key) return@launch
                _state.update { state ->
                    val existing = state.rankingAlbums.mapTo(mutableSetOf()) { it.id }
                    val merged = state.rankingAlbums + page.albums.filter { existing.add(it.id) }
                    state.copy(
                        rankingAlbums = merged,
                        rankingAlbumStats = state.rankingAlbumStats + page.stats,
                        rankingTotal = page.total.coerceAtLeast(merged.size),
                        rankingPage = nextPage,
                        rankingHasMore = page.hasMore,
                        rankingLoadingMore = false,
                    )
                }
            } catch (error: Exception) {
                if (_state.value.selectedRankingKey != key) return@launch
                _state.update {
                    it.copy(rankingLoadingMore = false, message = describe(error))
                }
            }
        }
    }

    fun selectTab(tabId: Int) {
        val pageId = _state.value.channelId
        if (pageId <= 0) return
        _state.update { it.copy(tabId = tabId, homeLoading = true, homeError = null) }
        viewModelScope.launch {
            runCatching {
                val experience = withContext(Dispatchers.IO) {
                    XmlyExperience(container.client(container.activeAccount))
                }
                loadChannel(experience, pageId, tabId)
            }.onFailure { error ->
                _state.update { it.copy(homeLoading = false, homeError = describe(error)) }
            }
        }
    }

    /** A channel with tabs loads its first tab, matching the original client. */
    private fun loadChannel(experience: XmlyExperience, pageId: Int, tabId: Int?) {
        viewModelScope.launch {
            try {
                var content = withContext(Dispatchers.IO) { experience.home(pageId, tabId) }
                var selectedTab = tabId
                if (tabId == null && content.tabs.isNotEmpty()) {
                    selectedTab = content.tabs.first().tabId
                    content = withContext(Dispatchers.IO) { experience.home(pageId, selectedTab) }
                }
                _state.update {
                    it.copy(
                        sections = content.sections,
                        tabs = if (tabId == null) content.tabs else content.tabs.ifEmpty { it.tabs },
                        tabId = selectedTab,
                        homeLoading = false,
                        homeError = null,
                    )
                }
            } catch (error: Exception) {
                _state.update {
                    it.copy(homeLoading = false, homeError = describe(error), sections = emptyList())
                }
            }
        }
    }

    private fun loadCategoriesAndFirstPage(experience: XmlyExperience) {
        viewModelScope.launch {
            val currentGroups = _state.value.categoryGroups
            val groups = if (currentGroups.isNotEmpty()) {
                currentGroups
            } else {
                runCatching { withContext(Dispatchers.IO) { experience.categories() } }
                    .getOrDefault(emptyList())
            }
            if (groups.isEmpty()) return@launch
            val allCats = groups.flatMap { it.categories }
            val (visibleCats, hiddenCats) = applyCategoryPreferences(allCats)
            val activeId = _state.value.selectedCategoryId.takeIf { id -> visibleCats.any { it.id == id } }
                ?: visibleCats.firstOrNull { it.id == 3 }?.id
                ?: visibleCats.first().id
            _state.update {
                it.copy(
                    categoryGroups = groups,
                    visibleCategories = visibleCats,
                    hiddenCategories = hiddenCats,
                    selectedCategoryId = activeId,
                )
            }
            fetchCategoryAlbums(
                categoryId = activeId,
                subcategory = _state.value.selectedSubcategory,
                sort = _state.value.categorySort,
                page = 1,
                append = false,
            )
        }
    }

    fun selectCategory(categoryId: Int) {
        if (categoryId <= 0) return
        val current = _state.value
        // If user picks a currently hidden category from the all-categories sheet, restore it automatically.
        if (current.hiddenCategories.any { it.id == categoryId }) {
            showCategory(categoryId)
        }
        if (_state.value.selectedCategoryId == categoryId && _state.value.selectedSubcategory == null && _state.value.categoryAlbums.isNotEmpty()) {
            return
        }
        _state.update {
            it.copy(
                selectedCategoryId = categoryId,
                selectedSubcategory = null,
                categoryAlbums = emptyList(),
                categoryAlbumStats = emptyMap(),
                categoryPage = 0,
                categoryHasMore = false,
                categoryLoading = true,
                categoryLoadingMore = false,
            )
        }
        fetchCategoryAlbums(
            categoryId = categoryId,
            subcategory = null,
            sort = _state.value.categorySort,
            page = 1,
            append = false,
        )
    }

    private fun applyCategoryPreferences(
        all: List<com.makizhang.yueting.model.HomeCategory>,
    ): Pair<List<com.makizhang.yueting.model.HomeCategory>, List<com.makizhang.yueting.model.HomeCategory>> {
        if (all.isEmpty()) return emptyList<com.makizhang.yueting.model.HomeCategory>() to emptyList()
        val (savedOrder, savedHidden) = runCatching { container.categoryPreferences() }
            .getOrDefault(emptyList<Int>() to emptySet())
        val byId = all.associateBy { it.id }
        val hidden = all.filter { it.id in savedHidden }
        val hiddenIds = hidden.mapTo(mutableSetOf()) { it.id }
        val orderedVisible = buildList {
            for (id in savedOrder) {
                val item = byId[id]
                if (item != null && id !in hiddenIds) add(item)
            }
            val added = mapTo(mutableSetOf()) { it.id }
            for (item in all) {
                if (item.id !in hiddenIds && item.id !in added) add(item)
            }
        }
        return if (orderedVisible.isNotEmpty()) {
            orderedVisible to hidden
        } else {
            all to emptyList()
        }
    }

    private fun persistCategoryLayout(
        visible: List<com.makizhang.yueting.model.HomeCategory>,
        hidden: List<com.makizhang.yueting.model.HomeCategory>,
    ) {
        runCatching {
            container.setCategoryPreferences(
                visible.map { it.id },
                hidden.mapTo(mutableSetOf()) { it.id },
            )
        }
    }

    fun moveCategory(categoryId: Int, delta: Int) {
        val current = _state.value
        val list = current.visibleCategories.toMutableList()
        val index = list.indexOfFirst { it.id == categoryId }
        val target = index + delta
        if (index < 0 || target !in list.indices) return
        list.add(target, list.removeAt(index))
        persistCategoryLayout(list, current.hiddenCategories)
        _state.update { it.copy(visibleCategories = list) }
    }

    fun hideCategory(categoryId: Int) {
        val current = _state.value
        if (current.visibleCategories.size <= 1) {
            _state.update { it.copy(message = "至少保留一个分类") }
            return
        }
        val item = current.visibleCategories.firstOrNull { it.id == categoryId } ?: return
        val visible = current.visibleCategories - item
        val hidden = current.hiddenCategories + item
        persistCategoryLayout(visible, hidden)
        _state.update { it.copy(visibleCategories = visible, hiddenCategories = hidden) }
        if (current.selectedCategoryId == categoryId) {
            selectCategory(visible.first().id)
        }
    }

    fun showCategory(categoryId: Int) {
        val current = _state.value
        val item = current.hiddenCategories.firstOrNull { it.id == categoryId } ?: return
        val hidden = current.hiddenCategories - item
        val visible = current.visibleCategories + item
        persistCategoryLayout(visible, hidden)
        _state.update { it.copy(visibleCategories = visible, hiddenCategories = hidden) }
    }

    fun resetCategories() {
        runCatching { container.setCategoryPreferences(emptyList(), emptySet()) }
        val all = _state.value.categoryGroups.flatMap { it.categories }
        _state.update { it.copy(visibleCategories = all, hiddenCategories = emptyList()) }
    }

    fun selectSubcategory(subcategory: String?) {
        if (_state.value.selectedSubcategory == subcategory && _state.value.categoryAlbums.isNotEmpty()) return
        val categoryId = _state.value.selectedCategoryId
        _state.update {
            it.copy(
                selectedSubcategory = subcategory,
                categoryAlbums = emptyList(),
                categoryAlbumStats = emptyMap(),
                categoryPage = 0,
                categoryHasMore = false,
                categoryLoading = true,
                categoryLoadingMore = false,
            )
        }
        fetchCategoryAlbums(
            categoryId = categoryId,
            subcategory = subcategory,
            sort = _state.value.categorySort,
            page = 1,
            append = false,
        )
    }

    fun selectCategorySort(sort: Int) {
        if (_state.value.categorySort == sort) return
        val current = _state.value
        _state.update {
            it.copy(
                categorySort = sort,
                categoryAlbums = emptyList(),
                categoryAlbumStats = emptyMap(),
                categoryPage = 0,
                categoryHasMore = false,
                categoryLoading = true,
                categoryLoadingMore = false,
            )
        }
        fetchCategoryAlbums(
            categoryId = current.selectedCategoryId,
            subcategory = current.selectedSubcategory,
            sort = sort,
            page = 1,
            append = false,
        )
    }

    fun loadMoreCategoryAlbums() {
        val current = _state.value
        if (current.categoryLoading || current.categoryLoadingMore || !current.categoryHasMore) return
        if (current.selectedCategoryId <= 0) return
        _state.update { it.copy(categoryLoadingMore = true) }
        fetchCategoryAlbums(
            categoryId = current.selectedCategoryId,
            subcategory = current.selectedSubcategory,
            sort = current.categorySort,
            page = current.categoryPage + 1,
            append = true,
        )
    }

    fun selectNovelSubcategory(subcategory: String?) {
        if (_state.value.novelSubcategory == subcategory && (subcategory == null || _state.value.novelAlbums.isNotEmpty())) {
            return
        }
        if (subcategory == null) {
            ++novelSeq
            _state.update {
                it.copy(
                    novelSubcategory = null,
                    novelLoading = false,
                    novelLoadingMore = false,
                )
            }
            return
        }
        _state.update {
            it.copy(
                novelSubcategory = subcategory,
                novelAlbums = emptyList(),
                novelAlbumStats = emptyMap(),
                novelPage = 0,
                novelHasMore = false,
                novelLoading = true,
                novelLoadingMore = false,
            )
        }
        fetchNovelAlbums(subcategory = subcategory, sort = _state.value.novelSort, page = 1, append = false)
    }

    fun selectNovelSort(sort: Int) {
        val current = _state.value
        if (current.novelSort == sort) return
        _state.update {
            it.copy(
                novelSort = sort,
                novelAlbums = emptyList(),
                novelAlbumStats = emptyMap(),
                novelPage = 0,
                novelHasMore = false,
                novelLoading = current.novelSubcategory != null,
                novelLoadingMore = false,
            )
        }
        val sub = current.novelSubcategory ?: return
        fetchNovelAlbums(subcategory = sub, sort = sort, page = 1, append = false)
    }

    fun loadMoreNovelAlbums() {
        val current = _state.value
        val sub = current.novelSubcategory ?: return
        if (current.novelLoading || current.novelLoadingMore || !current.novelHasMore) return
        _state.update { it.copy(novelLoadingMore = true) }
        fetchNovelAlbums(subcategory = sub, sort = current.novelSort, page = current.novelPage + 1, append = true)
    }

    private fun fetchNovelAlbums(
        subcategory: String,
        sort: Int,
        page: Int,
        append: Boolean,
    ) {
        val seq = ++novelSeq
        if (!append) _state.update { it.copy(novelLoading = true) }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) {
                    val experience = XmlyExperience(container.client(container.activeAccount))
                    experience.categoryAlbums(
                        categoryId = 3,
                        subcategory = subcategory,
                        sort = sort,
                        page = page,
                        pageSize = 20,
                    )
                }
                if (seq != novelSeq) return@launch
                _state.update { current ->
                    val mergedAlbums = if (append) {
                        val existing = current.novelAlbums.mapTo(mutableSetOf()) { it.id }
                        current.novelAlbums + result.albums.filter { existing.add(it.id) }
                    } else {
                        result.albums
                    }
                    val mergedStats = if (append) {
                        current.novelAlbumStats + result.stats
                    } else {
                        result.stats
                    }
                    current.copy(
                        novelAlbums = mergedAlbums,
                        novelAlbumStats = mergedStats,
                        novelPage = page,
                        novelHasMore = result.hasMore,
                        novelLoading = false,
                        novelLoadingMore = false,
                    )
                }
            } catch (error: Exception) {
                if (seq != novelSeq) return@launch
                _state.update {
                    it.copy(
                        novelLoading = false,
                        novelLoadingMore = false,
                        novelHasMore = if (append) false else it.novelHasMore,
                        homeError = if (!append) describe(error) else it.homeError,
                    )
                }
            }
        }
    }

    private fun fetchCategoryAlbums(
        categoryId: Int,
        subcategory: String?,
        sort: Int,
        page: Int,
        append: Boolean,
    ) {
        val seq = ++categorySeq
        if (!append) {
            _state.update { it.copy(categoryLoading = true) }
        }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) {
                    val experience = XmlyExperience(container.client(container.activeAccount))
                    experience.categoryAlbums(
                        categoryId = categoryId,
                        subcategory = subcategory,
                        sort = sort,
                        page = page,
                        pageSize = 20,
                    )
                }
                if (seq != categorySeq) return@launch
                _state.update { current ->
                    val mergedAlbums = if (append) {
                        val existing = current.categoryAlbums.mapTo(mutableSetOf()) { it.id }
                        current.categoryAlbums + result.albums.filter { existing.add(it.id) }
                    } else {
                        result.albums
                    }
                    val mergedStats = if (append) {
                        current.categoryAlbumStats + result.stats
                    } else {
                        result.stats
                    }
                    current.copy(
                        categoryAlbums = mergedAlbums,
                        categoryAlbumStats = mergedStats,
                        categoryPage = page,
                        categoryHasMore = result.hasMore,
                        categoryLoading = false,
                        categoryLoadingMore = false,
                    )
                }
            } catch (error: Exception) {
                if (seq != categorySeq) return@launch
                _state.update {
                    it.copy(
                        categoryLoading = false,
                        categoryLoadingMore = false,
                        categoryHasMore = if (append) false else it.categoryHasMore,
                        homeError = if (!append) describe(error) else it.homeError,
                    )
                }
            }
        }
    }

    // ------------------------------------------------------------------ search

    fun search(query: String, kind: String = _state.value.searchKind) {
        if (query.isBlank()) return
        _state.update {
            it.copy(
                query = query,
                searchKind = kind,
                searching = true,
                searchError = null,
                album = null,
                tracks = emptyList(),
                albums = emptyList(),
                searchPage = 0,
                searchTotal = 0,
                searchMore = false,
                searchLoadingMore = false,
            )
        }
        viewModelScope.launch {
            try {
                val page = withContext(Dispatchers.IO) {
                    container.client(container.activeAccount).search(query, kind = kind)
                }
                _state.update {
                    it.copy(
                        searching = false,
                        tracks = page.tracks,
                        albums = page.albums,
                        searchPage = page.page,
                        searchTotal = page.total,
                        searchMore = hasAnotherPage(page, page.tracks.size + page.albums.size),
                    )
                }
            } catch (error: Exception) {
                _state.update { it.copy(searching = false, searchError = describe(error)) }
            }
        }
    }

    /**
     * Appends the next result page.
     *
     * The search endpoint always answered with a single page of 20 rows, so the
     * list simply stopped even when thousands of matches existed. A failure here
     * stays silent: the rows already on screen remain usable and the footer just
     * stops offering more.
     */
    fun searchMore() {
        val snapshot = _state.value
        if (snapshot.query.isBlank() || snapshot.searching || snapshot.searchLoadingMore) return
        if (!snapshot.searchMore) return
        val kind = snapshot.searchKind
        val next = snapshot.searchPage + 1
        _state.update { it.copy(searchLoadingMore = true) }
        viewModelScope.launch {
            try {
                val page = withContext(Dispatchers.IO) {
                    container.client(container.activeAccount)
                        .search(snapshot.query, kind = kind, page = next)
                }
                _state.update { state ->
                    // A keyword typed meanwhile must not be polluted by the page
                    // that was already in flight.
                    if (state.query != snapshot.query || state.searchKind != kind) {
                        state.copy(searchLoadingMore = false)
                    } else {
                        val tracks = (state.tracks + page.tracks).distinctBy { it.id }
                        val albums = (state.albums + page.albums).distinctBy { it.id }
                        val arrived = page.tracks.size + page.albums.size
                        state.copy(
                            tracks = tracks,
                            albums = albums,
                            searchPage = next,
                            searchTotal = page.total,
                            searchLoadingMore = false,
                            searchMore = arrived > 0 && hasAnotherPage(page, tracks.size + albums.size),
                        )
                    }
                }
            } catch (error: Exception) {
                _state.update { it.copy(searchLoadingMore = false, searchMore = false) }
            }
        }
    }

    /** An empty page or an unknown total ends the list. */
    private fun hasAnotherPage(page: SearchPage, loaded: Int): Boolean {
        if (loaded == 0) return false
        if (page.total > 0) return loaded < page.total
        return page.tracks.size + page.albums.size >= page.pageSize
    }

    fun clearSearch() = _state.update {
        it.copy(
            query = "",
            tracks = emptyList(),
            albums = emptyList(),
            searchError = null,
            searchPage = 0,
            searchTotal = 0,
            searchMore = false,
            searchLoadingMore = false,
        )
    }

    fun openAlbum(albumId: String) {
        val asc = _state.value.albumAscending
        _state.update {
            it.copy(
                album = null,
                albumLoading = true,
                albumError = null,
                albumSimilar = emptyList(),
                albumSimilarLoading = true,
                albumRangeStart = null,
                albumRangeEnd = null,
                albumRangeBusy = false,
            )
        }
        viewModelScope.launch {
            try {
                val client = container.client(container.activeAccount)
                val (page, resume) = coroutineScope {
                    val detail = async(Dispatchers.IO) { client.album(albumId, ascending = asc) }
                    // One extra lookup beside the album fetch; it only decides how
                    // the big play button is labelled, so a failure stays harmless.
                    val where = async(Dispatchers.IO) {
                        runCatching {
                            XmlyHistory(client).newest().firstOrNull {
                                it.track.albumKey == xmlyIdentifier(albumId)
                            }
                        }.getOrNull()
                    }
                    detail.await() to where.await()
                }
                _state.update { it.copy(album = page, albumLoading = false, albumResume = resume) }
            } catch (error: Exception) {
                _state.update {
                    it.copy(albumLoading = false, albumError = describe(error), albumSimilarLoading = false)
                }
                return@launch
            }
            // Recommendations never block the episode list: they fill in when ready.
            runCatching {
                withContext(Dispatchers.IO) {
                    XmlyExperience(container.client(container.activeAccount)).albumSimilar(albumId)
                }
            }.onSuccess { albums ->
                _state.update { it.copy(albumSimilar = albums, albumSimilarLoading = false) }
            }.onFailure {
                _state.update { it.copy(albumSimilarLoading = false) }
            }
        }
    }

    fun closeAlbum() = _state.update {
        it.copy(
            album = null,
            albumError = null,
            albumLoading = false,
            albumRangeStart = null,
            albumRangeEnd = null,
            albumRangeBusy = false,
            albumResume = null,
            albumSimilar = emptyList(),
            albumSimilarLoading = false,
        )
    }

    /**
     * Limits the episode list to `[start]..[end]` and loads whatever album pages
     * that window needs. Long serials run to thousands of episodes while the
     * album endpoint pages 200 at a time, so jumping to 900..1000 has to fetch.
     */
    /** Switches album list between ascending (oldest first) and descending (newest first). */
    fun setAlbumAscending(ascending: Boolean) {
        if (_state.value.albumAscending == ascending) return
        container.setCatalogueAscending(ascending)
        _state.update { it.copy(albumAscending = ascending) }
        val openId = _state.value.album?.album?.id
        if (!openId.isNullOrEmpty()) openAlbum(openId)
    }

    /**
     * Fetches and filters an ordinal window [from]..[to] (1-based episode numbers).
     *
     * Episode ordinals (orderNo / officialPosition) always mean the natural
     * ascending episode number: 1 = first episode, total = latest episode.
     * Page math differs for ascending vs descending catalogues so descending
     * albums never filter only the already-loaded newest page into an empty list.
     */
    fun setAlbumRange(start: Int?, end: Int?) {
        val page = _state.value.album ?: return
        val ascending = _state.value.albumAscending
        if (start == null || end == null) {
            _state.update { current ->
                val p = current.album
                val ordered = sortTracksForOrder(p?.tracks.orEmpty(), ascending)
                current.copy(
                    album = p?.let { pg -> com.makizhang.yueting.model.AlbumPage(pg.album, ordered, pg.page, pg.pageSize, pg.total) },
                    albumRangeStart = null,
                    albumRangeEnd = null,
                )
            }
            return
        }
        val total = maxOf(page.total, page.tracks.size)
        val from = start.coerceIn(1, total)
        val to = end.coerceIn(from, total)
        val neededCount = to - from + 1
        val localMatch = page.tracks.count { track ->
            val ord = track.orderNo ?: return@count false
            ord in from..to
        }
        if (localMatch >= neededCount) {
            val ordered = sortTracksForOrder(page.tracks, ascending)
            _state.update { current ->
                val curPg = current.album ?: page
                current.copy(
                    album = com.makizhang.yueting.model.AlbumPage(curPg.album, ordered, curPg.page, curPg.pageSize, curPg.total),
                    albumRangeStart = from,
                    albumRangeEnd = to,
                )
            }
            return
        }
        _state.update { it.copy(albumRangeStart = from, albumRangeEnd = to, albumRangeBusy = true) }
        val requestAscending = ascending
        viewModelScope.launch {
            try {
                val size = com.makizhang.yueting.model.XMLY_ALBUM_PAGE_SIZE
                // Interface page numbers for the requested natural ordinals in the active order.
                val firstPage = ((if (requestAscending) from - 1 else total - to).coerceAtLeast(0)) / size + 1
                val lastPage = (((if (requestAscending) to - 1 else total - from).coerceAtLeast(0)) / size + 1).coerceAtLeast(firstPage)
                val merged = withContext(Dispatchers.IO) {
                    val client = container.client(container.activeAccount)
                    var tracks = page.tracks
                    for (index in firstPage..lastPage) {
                        val next = client.album(page.album.id, page = index, ascending = requestAscending)
                        tracks = (tracks + next.tracks).distinctBy { track -> track.id }
                    }
                    sortTracksForOrder(tracks, requestAscending)
                }
                _state.update { current ->
                    if (current.album?.album?.id != page.album.id) return@update current
                    current.copy(
                        album = com.makizhang.yueting.model.AlbumPage(
                            album = current.album.album,
                            tracks = merged,
                            page = current.album.page,
                            pageSize = current.album.pageSize,
                            total = current.album.total,
                        ),
                        albumRangeBusy = false,
                    )
                }
            } catch (error: Exception) {
                _state.update { it.copy(albumRangeBusy = false, message = describe(error)) }
            }
        }
    }

    private fun sortTracksForOrder(list: List<Track>, ascending: Boolean): List<Track> {
        return if (ascending) list.sortedBy { it.orderNo ?: Int.MAX_VALUE }
        else list.sortedByDescending { it.orderNo ?: Int.MIN_VALUE }
    }

    // ------------------------------------------------------------------ player

    fun play(track: Track, resumePositionMs: Long = 0) = playQueue(listOf(track), 0, resumePositionMs)

    /**
     * Plays [track] together with the album page it belongs to.
     *
     * Both history entries and search results only carry a single episode, so
     * playing them directly left the queue with one item: next/previous did
     * nothing and playback stopped at the end. The containing page is loaded
     * instead, which keeps neighbouring episodes reachable; the page is found
     * from the episode ordinal so no extra lookup is needed first.
     */
    fun playInAlbum(track: Track, resumePositionMs: Long = 0) {
        val album = track.albumKey
        if (album.isEmpty()) {
            play(track, resumePositionMs)
            return
        }
        // A history row carries no ordinal, but its title usually spells one out;
        // that hint lets the lookup ask for one page instead of walking the album.
        val hint = track.orderNo ?: track.episode ?: episodeHint(track.title)
        // The lookup takes a round trip, so a second tap can land while the
        // first one is still in flight. Taking a token here means the late
        // answer is dropped instead of hijacking playback.
        val request = ++playRequest
        viewModelScope.launch {
            val located = runCatching {
                withContext(Dispatchers.IO) {
                    val client = container.client(container.activeAccount)
                    val data = client.albumPageWith(album, track.id, hint) ?: return@withContext null
                    val index = data.tracks.indexOfFirst { it.id == track.id }
                    if (index >= 0) Triple(data.tracks, index, data) else null
                }
            }.getOrNull()
            if (request != playRequest) return@launch
            if (located != null) {
                // The page holds a slice; the rest of the album is pulled in by
                // the queue loader once playback starts.
                playQueue(located.first, located.second, resumePositionMs)
            } else {
                // Album lookup failed or the episode is gone: keep the single
                // track playable rather than dropping the tap.
                play(track, resumePositionMs)
            }
        }
    }

    /**
     * Loads the remaining catalogue pages and widens the queue to the album.
     *
     * Batches are merged one at a time so the list grows while the user watches
     * it, and every merge re-checks that playback has not moved elsewhere.
     */
    /**
     * Pulls the whole album into the play list.
     *
     * Playing one episode used to leave the queue holding only the page it came
     * from, so a 1500-episode serial offered a hundred entries. Every entry
     * point now ends up here: the album is paged in the background, three pages
     * at a time, and each arrival widens the list around the playing episode.
     */
    private fun ensureFullAlbumQueue(albumId: String) {
        if (albumId.isEmpty()) return
        val current = _state.value
        if (queueAlbumId == albumId && extendQueueJob?.isActive == true) return
        if (queueAlbumId == albumId && queueAlbumTotal > 0 && current.queueAll.size >= queueAlbumTotal) return
        extendQueueJob?.cancel()
        queueAlbumId = albumId
        queueAlbumTotal = 0
        extendQueueJob = viewModelScope.launch {
            _state.update { it.copy(queueLoading = true) }
            try {
                val client = container.client(container.activeAccount)
                val first = withContext(Dispatchers.IO) { client.album(albumId, page = 1) }
                if (queueAlbumId != albumId) return@launch
                val pageSize = first.pageSize.coerceAtLeast(1)
                val total = first.total
                val pages = ((total + pageSize - 1) / pageSize).coerceAtMost(MAX_ALBUM_PAGES)
                val loaded = sortedMapOf(1 to first.tracks)
                mergePages(loaded).takeIf { it.isNotEmpty() }?.let { extendQueue(albumId, it) }
                if (pages > 1) {
                    for (batch in (2..pages).chunked(QUEUE_PAGE_FETCH)) {
                        if (queueAlbumId != albumId) return@launch
                        val results = coroutineScope {
                            batch.map { index ->
                                async(Dispatchers.IO) {
                                    index to runCatching { client.album(albumId, page = index) }.getOrNull()
                                }
                            }.awaitAll()
                        }
                        for ((index, data) in results) {
                            if (data != null) loaded[index] = data.tracks
                        }
                        val merged = mergePages(loaded)
                        if (merged.isNotEmpty()) extendQueue(albumId, merged)
                        // A 3000-episode album is dozens of pages; a short gap keeps
                        // the background fill from competing with the page the user
                        // is opening on a slow connection.
                        delay(QUEUE_BATCH_GAP_MS)
                    }
                }
                queueAlbumTotal = total
            } catch (_: Exception) {
                // Paging can fail on a flaky network; the episodes that did
                // arrive stay, and the next play retries the missing ones.
            } finally {
                _state.update { it.copy(queueLoading = false) }
            }
        }
    }

    /** Flattens the loaded pages in order, dropping episodes seen twice. */
    private fun mergePages(pages: Map<Int, List<Track>>): List<Track> {
        val seen = HashSet<String>()
        val out = ArrayList<Track>()
        for (page in pages.keys.sorted()) {
            for (track in pages.getValue(page)) {
                if (seen.add(track.id)) out += track
            }
        }
        return out
    }

    /** Swaps in a longer album list without touching playback. */
    private fun extendQueue(albumId: String, tracks: List<Track>) {
        val current = _state.value
        val anchorId = current.queue.getOrNull(current.queueIndex)?.id ?: current.playing?.id ?: return
        val belongs = (current.queueAll + current.queue).any { it.albumKey == albumId }
        if (!belongs) return
        val index = tracks.indexOfFirst { it.id == anchorId }
        if (index < 0) return
        val from = current.queueFrom
        val to = current.queueTo
        val window = if (from != null && to != null) {
            tracks.filter { track ->
                val order = track.orderNo ?: (tracks.indexOf(track) + 1)
                order in from..to
            }
        } else {
            tracks
        }
        if (window.isEmpty()) return
        val windowIndex = window.indexOfFirst { it.id == anchorId }.coerceAtLeast(0)
        android.util.Log.i("YueTingQueue", "extendQueue apply: all=${tracks.size} window=${window.size} idx=$windowIndex anchor=$anchorId")
        _state.update {
            it.copy(queueAll = tracks, queue = window, queueIndex = windowIndex)
        }
        publishQueue()
    }

    /** Plays [track] inside [queue] so next/previous walk the same list. */
    fun playQueue(
        queue: List<Track>,
        index: Int,
        resumePositionMs: Long = 0,
        /** True when the queue itself moved on (episode ended); failures are retried. */
        autoAdvance: Boolean = false,
    ) {
        if (!autoAdvance) {
            autoAdvanceJob?.cancel()
            autoAdvanceRetries = 0
            // User-picked entry point binds queue playback to the current account
            // so background paging/switches never resolve paid tracks anonymously.
            queueAccountIdentity = container.activeAccount
        }
        val track = queue.getOrNull(index) ?: return
        val previous = _state.value
        val keepFull = previous.queueAll.isNotEmpty() && (queue === previous.queue || queue === previous.queueAll)
        val keepRange = keepFull && queue === previous.queue
        if (!keepFull) {
            val sameAlbum = previous.playing?.albumKey?.isNotEmpty() == true &&
                previous.playing.albumKey == track.albumKey
            if (!sameAlbum) extendQueueJob?.cancel()
        }
        android.util.Log.i("YueTingQueue", "playQueue in=${queue.size} idx=$index keepFull=$keepFull keepRange=$keepRange prevAll=${previous.queueAll.size} prevQueue=${previous.queue.size}")
        AppLog.i(
            "player",
            "playQueue track=${track.id} album=${track.albumKey} size=${queue.size} index=$index " +
                "resume=$resumePositionMs ${accountTag()}",
        )
        lastPlayStartedAt = System.currentTimeMillis()
        outroSkippedTrackId = null
        // Report the outgoing track before the player swaps media.
        if (sessionTrack != null && sessionTrack?.id != track.id) syncProgress()
        _state.update {
            if (keepFull) {
                it.copy(
                    message = null,
                    queue = queue,
                    queueFrom = if (keepRange) it.queueFrom else null,
                    queueTo = if (keepRange) it.queueTo else null,
                    queueIndex = index,
                )
            } else {
                it.copy(
                    message = null,
                    queue = queue,
                    queueAll = queue,
                    queueFrom = null,
                    queueTo = null,
                    queueIndex = index,
                )
            }
        }
        val request = ++playRequest
        resolvingPlayRequest = true
        viewModelScope.launch {
            try {
                val quality = _state.value.quality
                // A downloaded episode plays from disk: no resolution round trip,
                // no signed URL to expire, and it works with no network at all.
                val localUri = container.downloads.localUri(track.id)
                var url = localUri.orEmpty()
                var played = track
                var label = if (localUri != null) "本地文件" else ""
                var requiresReward = false
                if (localUri == null) {
                    val resolved = resolveTrackWithRetry(track.number, quality, request)
                        ?: return@launch
                    url = resolved.url
                    played = resolved.track
                    label = resolved.actualQuality
                    requiresReward = resolved.requiresReward
                }
                // A newer tap already won; drop this result instead of overriding it.
                if (request != playRequest) return@launch
                // Metering starts before audio does, so an empty balance refuses
                // playback instead of stopping it a second later.
                checkMetering(played, requiresReward, prepaid = localUri != null)
                val albumKey = played.albumKey.ifEmpty { track.albumKey }
                val segment = ensureSkipSegment(albumKey)
                applyRecommendedSkipState(albumKey, segment)
                val startAt = if (resumePositionMs > 0) {
                    resumePositionMs
                } else {
                    introSeekMs(played.duration, albumKey)
                }
                playback.setVolume(_state.value.playVolume)
                playback.setSpeed(_state.value.speed)
                // The resolve payload does not always carry the length, but the
                // catalogue entry does; the notification needs it to show a total.
                val durationSeconds = played.duration.takeIf { it > 0 }
                    ?: queue.getOrNull(index)?.duration
                    ?: 0.0
                playback.start(
                    url = url,
                    title = played.title,
                    artist = listOfNotNull(
                        played.album.takeIf { it.isNotEmpty() },
                        played.artist.takeIf { it.isNotEmpty() },
                    ).joinToString(" · "),
                    artworkUrl = played.coverUrl,
                    mediaId = played.id,
                    durationMs = (durationSeconds * 1000).toLong(),
                    startPositionMs = startAt,
                    cacheKey = com.makizhang.yueting.player.AudioCache.key(
                        played.id,
                        label,
                        container.activeAccount,
                    ),
                ) {
                    if (request != playRequest) return@start
                    resolvingPlayRequest = false
                    playbackNeedsResolve = false
                    pendingAuthTrackId = null
                    pendingAuthPositionMs = 0L
                    autoAdvanceRetries = 0
                    autoAdvanceJob?.cancel()
                    AppLog.i(
                        "player",
                        "started track=${played.id} quality=$label reward=$requiresReward " +
                            "local=${localUri != null} ${accountTag()}",
                    )
                    sessionTrack = played
                    sessionStartedAt = System.currentTimeMillis()
                    sessionIdentity = container.activeAccount
                    _state.update {
                        it.copy(
                            playing = played,
                            playingQuality = label,
                            restoredSession = false,
                        )
                    }
                    prefetchDanmaku(played.number)
                    publishQueue()
                    persistSession(startAt.toLong())
                    // Whatever the entry point was, the play list becomes the
                    // whole album from here on.
                    played.albumKey.takeIf { it.isNotEmpty() }?.let { ensureFullAlbumQueue(it) }
                    // Record the switch immediately: leaving the app straight
                    // after picking another episode must still move the cloud
                    // history, and the exit write may not survive the process.
                    syncProgress()
                }
            } catch (error: Exception) {
                if (request == playRequest) {
                    resolvingPlayRequest = false
                    // The item was not loaded: the next play must resolve again,
                    // even when the player still holds the previous episode.
                    playbackNeedsResolve = true
                    PlaybackQueueBridge.notifyTransitionFinished()
                    if (error is XmlyException) {
                        AppLog.w(
                            "player",
                            "play failed track=${track.id} code=${error.code} ${error.message} ${accountTag()}",
                        )
                        if (error.code in AUTH_ERRORS) {
                            // Remember the episode so a later sign-in can resume
                            // it without walking the queue again.
                            pendingAuthTrackId = track.id
                            pendingAuthPositionMs = resumePositionMs
                        }
                    } else {
                        AppLog.e("player", "play failed track=${track.id} ${accountTag()}", error)
                    }
                    // A refused charge leaves the outgoing episode playing but
                    // unmetered, so stop it instead of listening for free.
                    if (error is XmlyException && error.code in HARD_BILLING_STOPS) playback.pause()
                    _state.update { state ->
                        val fallback = state.playing?.id?.let { id ->
                            state.queue.indexOfFirst { it.id == id }.takeIf { it >= 0 }
                        } ?: state.queueIndex
                        state.copy(queueIndex = fallback, message = describe(error))
                    }
                    if (autoAdvance) scheduleAutoAdvanceRetry(queue, index, track, error, request)
                }
            }
        }
    }

    /**
     * Retries the next episode a few times when the player rolled over but the
     * resolve failed.
     *
     * Only transient failures are retried: a refused charge or an expired login
     * needs the user, and retrying would hide the reason. The request token is
     * checked before the retry runs, so a late timer can never restart an
     * episode the user stopped or replaced in the meantime.
     */
    private fun scheduleAutoAdvanceRetry(
        queue: List<Track>,
        index: Int,
        failed: Track,
        error: Throwable,
        request: Int,
    ) {
        val retryable = if (error is XmlyException) {
            error.code !in AUTH_ERRORS && error.code !in BILLING_REFUSALS
        } else {
            true
        }
        if (!retryable || autoAdvanceRetries >= MAX_AUTO_ADVANCE_RETRIES) {
            AppLog.w(
                "player",
                "auto advance stopped track=${failed.id} attempts=$autoAdvanceRetries " +
                    "retryable=$retryable ${accountTag()}",
            )
            autoAdvanceRetries = 0
            return
        }
        autoAdvanceRetries++
        val waitMs = AUTO_ADVANCE_RETRY_MS * autoAdvanceRetries
        AppLog.w(
            "player",
            "auto advance failed track=${failed.id} attempt=$autoAdvanceRetries/" +
                "$MAX_AUTO_ADVANCE_RETRIES wait=${waitMs}ms ${accountTag()}",
        )
        _state.update { it.copy(message = "下一集加载失败，正在重试…") }
        autoAdvanceJob?.cancel()
        autoAdvanceJob = viewModelScope.launch {
            delay(waitMs)
            // Any user action bumps the request token; never override it.
            if (playRequest != request) return@launch
            if (_state.value.isPlaying) return@launch
            playQueue(queue, index, autoAdvance = true)
        }
    }

    /**
     * Opens the listening meter for a track that is about to start.
     *
     * Billed playback needs an account and a balance; anything else is free and
     * is metered only for the local record, never reported.
     */
    private suspend fun checkMetering(track: Track, requiresReward: Boolean, prepaid: Boolean) {
        val identity = container.activeAccount ?: return
        try {
            // Opening the meter reads and writes the ledger and, for billed
            // episodes, queries the listening balance. That is network and
            // fsync work: on the main thread Android throws
            // NetworkOnMainThreadException, which silently made every paid
            // episode unplayable once an account was signed in.
            withContext(Dispatchers.IO) {
                container.ledger.startWatch(
                    identity = identity,
                    trackId = track.id,
                    requiresReward = requiresReward,
                    prepaid = prepaid,
                    speed = _state.value.speed.toDouble(),
                )
            }
            AppLog.d(
                "billing",
                "meter start track=${track.id} reward=$requiresReward prepaid=$prepaid ${accountTag()}",
            )
        } catch (error: XmlyException) {
            AppLog.w(
                "billing",
                "meter start failed track=${track.id} reward=$requiresReward " +
                    "code=${error.code} ${error.message} ${accountTag()}",
            )
            throw error
        }
    }

    /** Feeds one device state change to the ledger, ignoring an inactive meter. */
    private fun meterDeviceState(save: Boolean = false) {
        if (!container.ledger.activeWatch) return
        // Disk writes must not run on the main thread: each transaction fsyncs.
        if (meterJob?.isActive == true) return
        meterJob = viewModelScope.launch(Dispatchers.IO) {
            runCatching {
                val playing = playback.state.value.playing
                if (save) {
                    container.ledger.observe(playing = playing, buffering = false, speed = _state.value.speed.toDouble())
                } else {
                    container.ledger.recordPlaybackState(
                        playing = playing,
                        buffering = false,
                        speed = _state.value.speed.toDouble(),
                    )
                }
            }.onFailure { error ->
                if (error is XmlyException) {
                    AppLog.w(
                        "billing",
                        "meter observe failed save=$save code=${error.code} ${error.message} ${accountTag()}",
                    )
                    // A meter that cannot report must not keep playing unmetered.
                    if (error.code in HARD_BILLING_STOPS) playback.pause()
                    _state.update { it.copy(message = describe(error)) }
                } else {
                    AppLog.e("billing", "meter observe failed save=$save", error)
                }
            }
        }
    }

    /**
     * Retries transient network errors when resolving an episode URL so a brief
     * radio wake-up stall while the screen is locked does not abort playback.
     */
    private var queueAccountIdentity: String? = null

    private suspend fun resolveTrackWithRetry(
        trackNumber: String,
        quality: String,
        request: Int,
        accountIdentity: String? = null,
    ): com.makizhang.yueting.model.ResolvedAudio? {
        val owner = accountIdentity?.takeIf { container.credentialsFor(it) != null }
            ?: queueAccountIdentity?.takeIf { container.credentialsFor(it) != null }
            ?: container.activeAccount
        var lastError: Exception? = null
        val delays = longArrayOf(0L, 1_200L, 2_500L)
        for (baseWait in delays) {
            var waitMs = baseWait
            if (lastError is com.makizhang.yueting.model.XmlyException) {
                val serverDelay = lastError.retryAfter?.seconds?.times(1000L)
                if (serverDelay != null && serverDelay in 1..15_000L) waitMs = maxOf(waitMs, serverDelay)
            }
            if (waitMs > 0) delay(waitMs)
            if (request != playRequest) return null
            try {
                return withContext(Dispatchers.IO) {
                    container.client(owner).resolve(trackNumber, quality)
                }
            } catch (error: Exception) {
                if (error is kotlinx.coroutines.CancellationException) throw error
                lastError = error
                // XmlyException (network/rate_limited/403 risk-control) is the common
                // transport failure here, not java.io.IOException: retry those too.
                if (!com.makizhang.yueting.api.isTransientResolveError(error)) throw error
            }
        }
        throw lastError ?: java.io.IOException("resolve failed")
    }

    private suspend fun resolveOnceWithRetry(
        client: com.makizhang.yueting.api.XmlyClient,
        trackNumber: String,
        quality: String,
    ): com.makizhang.yueting.model.ResolvedAudio {
        var lastError: Exception? = null
        val delays = longArrayOf(0L, 1_000L, 2_000L)
        for (waitMs in delays) {
            if (waitMs > 0) kotlinx.coroutines.delay(waitMs)
            try {
                return client.resolve(trackNumber, quality)
            } catch (error: Exception) {
                if (error is kotlinx.coroutines.CancellationException) throw error
                lastError = error
                if (!com.makizhang.yueting.api.isTransientResolveError(error)) throw error
            }
        }
        throw lastError ?: java.io.IOException("resolve failed")
    }

    /** Plays the currently opened album from [track]'s position. */
    /**
     * Restricts the play queue to one slice of episodes.
     *
     * The queue keeps the slice it was built from, so a second pick still works
     * after the first one narrowed it. Playback stays on the same episode when it
     * falls inside the new slice, otherwise it starts at the slice's first item.
     */
    fun setQueueRange(start: Int?, end: Int?) {
        val current = _state.value
        val full = current.queueAll.ifEmpty { current.queue }
        if (full.isEmpty()) return
        if (start == null || end == null) {
            val index = full.indexOfFirst { it.id == current.playing?.id }.coerceAtLeast(0)
            _state.update { it.copy(queueAll = full, queue = full, queueIndex = index, queueFrom = null, queueTo = null) }
            publishQueue()
            return
        }
        val window = full.filter { track ->
            val order = track.orderNo ?: (full.indexOf(track) + 1)
            order in start..end
        }
        if (window.isEmpty()) return
        val index = window.indexOfFirst { it.id == current.playing?.id }.coerceAtLeast(0)
        _state.update {
            it.copy(queueAll = full, queue = window, queueIndex = index, queueFrom = start, queueTo = end)
        }
        publishQueue()
    }

    fun playAlbum(track: Track) {
        val tracks = _state.value.albumTracks().ifEmpty { listOf(track) }
        playQueue(tracks, tracks.indexOf(track).coerceAtLeast(0))
    }

    /**
     * Starts the album where it was left off.
     *
     * The remembered episode is often outside the loaded page, so the containing
     * page is fetched when the visible list does not hold it.
     */
    fun playAlbumFrom(track: Track, resumePositionMs: Long = 0) {
        val tracks = _state.value.albumTracks()
        val index = tracks.indexOfFirst { it.id == track.id }
        if (index >= 0) playQueue(tracks, index, resumePositionMs) else playInAlbum(track, resumePositionMs)
    }

    /** Plays the "listening updates" feed from [track]'s position. */
    fun playUpdates(track: Track) {
        val tracks = _state.value.updates.map { it.track }
        val index = tracks.indexOfFirst { it.id == track.id }
        // The feed can drop an episode between the tap and the play; playing
        // the album around it is far better than ignoring the tap.
        if (index < 0) playInAlbum(track) else playQueue(tracks, index)
    }

    /**
     * Resolves the authoritative queue and index to step from.
     *
     * Anchoring on [UiState.playing] prevents stale indices or a browsed range
     * slice (that does not contain the playing episode) from jumping far ahead.
     */
    private fun activeQueueAndIndex(current: UiState): Pair<List<Track>, Int> {
        val playingId = current.playing?.id
        if (!resolvingPlayRequest && playingId != null) {
            val inSlice = current.queue.indexOfFirst { it.id == playingId }
            if (inSlice >= 0) return current.queue to inSlice
            val inFull = current.queueAll.indexOfFirst { it.id == playingId }
            if (inFull >= 0) return current.queueAll to inFull
        }
        return current.queue to current.queueIndex
    }

    fun next() {
        val current = _state.value
        val (list, base) = activeQueueAndIndex(current)
        val index = base + 1
        if (index >= list.size) {
            PlaybackQueueBridge.notifyTransitionFinished()
            _state.update { it.copy(message = "已是最后一集") }
            return
        }
        playQueue(list, index)
    }

    /**
     * Steps to the previous episode.
     *
     * This used to rewind the current episode when it had been playing for more
     * than five seconds, which made the previous button in the app, on the lock
     * screen and in the ColorOS media card look broken: it never moved back a
     * book chapter. Rewinding is what the -10s button is for.
     */
    fun previous() {
        val current = _state.value
        val (list, base) = activeQueueAndIndex(current)
        val index = base - 1
        if (index < 0) {
            playback.seekTo(0)
            PlaybackQueueBridge.notifyTransitionFinished()
            return
        }
        playQueue(list, index)
    }

    fun skipBy(deltaMs: Long) {
        playback.skipBy(deltaMs)
        publishPosition()
    }

    /** Mirrors the queue into the service so notification buttons know the bounds. */
    private fun publishQueue() {
        val current = _state.value
        val (list, index) = activeQueueAndIndex(current)
        PlaybackQueueBridge.publish(
            PlaybackQueueBridge.Snapshot(
                index = index,
                size = list.size,
                tracks = list,
                playingId = current.playing?.id,
            ),
        )
    }

    private var lastAdvanceAt = 0L

    /** When the last play request was issued, to ignore the outgoing item's ENDED. */
    private var lastPlayStartedAt = 0L

    /**
     * Rolls onto the next episode when one finishes on its own.
     *
     * The trim ticker advances at the tail as well, so the first caller wins and
     * the other one is dropped instead of skipping an episode.
     */
    private fun onTrackEnded(mediaId: String?) {
        val current = _state.value
        if (current.queue.isEmpty() && current.queueAll.isEmpty()) return
        if (resolvingPlayRequest) return
        val now = System.currentTimeMillis()
        // Swapping media makes the player report ENDED for the item that is
        // leaving; rolling on then would jump straight past the episode the user
        // just picked.
        if (mediaId != null && current.playing != null && mediaId != current.playing?.id) return
        if (now - lastPlayStartedAt < 1500L) return
        if (now - lastAdvanceAt < 2000L) return
        lastAdvanceAt = now
        syncProgress()
        if (current.sleepAtTrackEnd) {
            PlaybackQueueBridge.notifyTransitionFinished()
            pauseForSleep("本集播完，已停止播放")
            return
        }
        val (list, base) = activeQueueAndIndex(current)
        if (base < list.lastIndex) {
            playQueue(list, base + 1, autoAdvance = true)
        } else {
            PlaybackQueueBridge.notifyTransitionFinished()
            _state.update { it.copy(isPlaying = false) }
        }
    }

    fun setDanmakuEnabled(enabled: Boolean) {
        container.setDanmakuEnabled(enabled)
        _state.update { it.copy(danmakuEnabled = enabled) }
        if (enabled) {
            val number = _state.value.playing?.number.orEmpty()
            if (number.isNotEmpty() && _state.value.danmakuTrackNumber != number) {
                prefetchDanmaku(number)
            }
        } else {
            danmakuJob?.cancel()
            danmakuJob = null
        }
    }

    private fun prefetchDanmaku(number: String) {
        if (number.isEmpty() || !_state.value.danmakuEnabled) return
        danmakuCache[number]?.let { cached ->
            _state.update { it.copy(danmakuComments = cached, danmakuTrackNumber = number) }
            return
        }
        danmakuJob?.cancel()
        _state.update {
            if (it.danmakuTrackNumber == number) it
            else it.copy(danmakuComments = emptyList(), danmakuTrackNumber = number)
        }
        val identity = container.activeAccount
        danmakuJob = viewModelScope.launch {
            val fetched = runCatching {
                withContext(Dispatchers.IO) {
                    container.client(identity).trackComments(number, page = 1, pageSize = 30)
                }
            }.getOrNull() ?: return@launch
            cacheDanmaku(number, fetched.comments)
            _state.update { state ->
                if (state.playing?.number == number) {
                    state.copy(danmakuComments = fetched.comments, danmakuTrackNumber = number)
                } else {
                    state
                }
            }
        }
    }

    private fun cacheDanmaku(number: String, list: List<com.makizhang.yueting.model.Comment>) {
        if (number.isEmpty()) return
        danmakuCache.remove(number)
        danmakuCache[number] = list
        while (danmakuCache.size > 30) {
            val oldest = danmakuCache.keys.firstOrNull() ?: break
            danmakuCache.remove(oldest)
        }
    }

    // ------------------------------------------------------------------ comments

    /** Opens the comment sheet for whatever is playing (defaults to track scope). */
    fun openComments() {
        val track = _state.value.playing ?: return
        _state.update {
            it.copy(
                commentsOpen = true,
                commentsScope = "track",
                commentsAlbumId = track.albumKey.ifEmpty { null },
                comments = emptyList(),
                commentsPage = 0,
                commentsTotal = 0,
                commentsHasMore = false,
                commentsError = null,
            )
        }
        loadComments(track.number, 1)
    }

    /** Opens the album-level ("全书") comment sheet for [albumId]. */
    fun openAlbumComments(albumId: String) {
        val clean = albumId.trim()
        if (clean.isEmpty()) return
        _state.update {
            it.copy(
                commentsOpen = true,
                commentsScope = "album",
                commentsAlbumId = clean,
                comments = emptyList(),
                commentsPage = 0,
                commentsTotal = 0,
                commentsHasMore = false,
                commentsError = null,
            )
        }
        loadAlbumComments(clean, 1, _state.value.commentsHot)
    }

    fun setCommentsScope(scope: String) {
        val normalized = if (scope == "album") "album" else "track"
        val current = _state.value
        if (current.commentsScope == normalized && current.comments.isNotEmpty()) return
        if (normalized == "album") {
            val albumId = current.commentsAlbumId
                ?: current.playing?.albumKey?.takeIf { it.isNotEmpty() }
                ?: current.album?.album?.id
                ?: return
            _state.update {
                it.copy(
                    commentsScope = "album",
                    commentsAlbumId = albumId,
                    comments = emptyList(),
                    commentsPage = 0,
                    commentsTotal = 0,
                    commentsHasMore = false,
                    commentsError = null,
                )
            }
            loadAlbumComments(albumId, 1, current.commentsHot)
        } else {
            val track = current.playing ?: return
            _state.update {
                it.copy(
                    commentsScope = "track",
                    comments = emptyList(),
                    commentsPage = 0,
                    commentsTotal = 0,
                    commentsHasMore = false,
                    commentsError = null,
                )
            }
            loadComments(track.number, 1)
        }
    }

    fun setCommentsHot(hot: Boolean) {
        val current = _state.value
        if (current.commentsHot == hot && current.comments.isNotEmpty()) return
        val albumId = current.commentsAlbumId
            ?: current.album?.album?.id
            ?: current.playing?.albumKey?.takeIf { it.isNotEmpty() }
            ?: return
        _state.update {
            it.copy(
                commentsHot = hot,
                comments = emptyList(),
                commentsPage = 0,
                commentsTotal = 0,
                commentsHasMore = false,
                commentsError = null,
            )
        }
        loadAlbumComments(albumId, 1, hot)
    }

    fun closeComments() { _state.update { it.copy(commentsOpen = false) } }

    fun loadMoreComments() {
        val current = _state.value
        if (current.commentsLoading || !current.commentsHasMore) return
        if (current.commentsScope == "album") {
            val albumId = current.commentsAlbumId ?: return
            loadAlbumComments(albumId, current.commentsPage + 1, current.commentsHot)
        } else {
            val track = current.playing ?: return
            loadComments(track.number, current.commentsPage + 1)
        }
    }

    fun retryComments() {
        val current = _state.value
        if (current.commentsScope == "album") {
            val albumId = current.commentsAlbumId ?: return
            loadAlbumComments(albumId, 1, current.commentsHot)
        } else {
            val track = current.playing ?: return
            loadComments(track.number, 1)
        }
    }

    private fun loadAlbumComments(albumId: String, page: Int, hot: Boolean) {
        val identity = container.activeAccount
        _state.update { it.copy(commentsLoading = true, commentsError = null) }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) {
                    container.client(identity).albumComments(albumId, page = page, hot = hot)
                }
                _state.update { state ->
                    if (state.commentsScope != "album" || state.commentsAlbumId != albumId || state.commentsHot != hot) {
                        return@update state
                    }
                    state.copy(
                        comments = if (page <= 1) result.comments else state.comments + result.comments,
                        commentsPage = result.page,
                        commentsTotal = result.total,
                        commentsHasMore = result.hasMore,
                        commentsLoading = false,
                        commentsError = null,
                    )
                }
            } catch (error: Exception) {
                _state.update {
                    it.copy(commentsLoading = false, commentsError = describe(error))
                }
            }
        }
    }

    private fun loadComments(number: String, page: Int) {
        val identity = container.activeAccount
        _state.update { it.copy(commentsLoading = true, commentsError = null) }
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) {
                    container.client(identity).trackComments(number, page)
                }
                if (page <= 1) cacheDanmaku(number, result.comments)
                _state.update { state ->
                    val syncDanmaku = page <= 1 && state.playing?.number == number
                    state.copy(
                        comments = if (page <= 1) result.comments else state.comments + result.comments,
                        commentsPage = result.page,
                        commentsTotal = result.total,
                        commentsHasMore = result.hasMore,
                        commentsLoading = false,
                        commentsError = null,
                        danmakuComments = if (syncDanmaku) result.comments else state.danmakuComments,
                        danmakuTrackNumber = if (syncDanmaku) number else state.danmakuTrackNumber,
                    )
                }
            } catch (error: Exception) {
                _state.update {
                    it.copy(commentsLoading = false, commentsError = describe(error))
                }
            }
        }
    }

    /** Applies a speed picked in the player sheet and remembers it. */
    fun setSpeed(speed: Float) {
        val value = normalizeSpeed(speed)
        playback.setSpeed(value)
        container.setPlaySpeed(value)
        // The meter scales wall time by the rate, so it has to know immediately.
        viewModelScope.launch(Dispatchers.IO) {
            runCatching { container.ledger.sampleCurrentState(value.toDouble()) }
        }
        _state.update { it.copy(speed = value) }
    }

    /** Switches the sound preset; the service listens on [EffectBus]. */
    fun setVolumeBoostEnabled(enabled: Boolean) {
        container.setVolumeBoostEnabled(enabled)
        com.makizhang.yueting.player.VolumeBoostBus.publish(enabled)
        _state.update { it.copy(volumeBoostEnabled = enabled) }
    }

    fun setEffect(preset: String) {
        val resolved = EffectPreset.of(preset)
        val strength = _state.value.effectStrength
        container.setEffect(resolved.id, strength)
        EffectBus.publish(resolved, strength)
        _state.update { it.copy(effectPreset = resolved.id) }
    }

    fun setEffectStrength(strength: Int) {
        val value = strength.coerceIn(0, 100)
        val preset = EffectPreset.of(_state.value.effectPreset)
        container.setEffect(preset.id, value)
        EffectBus.publish(preset, value)
        _state.update { it.copy(effectStrength = value) }
    }

    /**
     * Writes the current progress before the app leaves the foreground.
     *
     * The cloud history was only written on pause, on a track change and by the
     * 60 second ticker, so closing the app during the first minute of an episode
     * recorded nothing at all.
     */
    fun onAppBackgrounded() {
        if (sessionTrack == null) return
        syncProgress()
    }

    /**
     * Reloads only the cloud history.
     *
     * The history tab shows what other episodes and albums were just played, so
     * it has to be re-read when the tab opens or the app returns; the full
     * listening refresh would also re-download subscriptions and favourites.
     */
    fun refreshHistory() = loadHistory(triggerFlush = true)

    /**
     * Reads the cloud history and merges in snapshots still waiting to upload.
     *
     * An episode played a second ago is then visible immediately, even when the
     * merge request has not reached the service yet.
     */
    private fun loadHistory(triggerFlush: Boolean) {
        if (!_state.value.signedIn) return
        val identity = container.activeAccount ?: return
        viewModelScope.launch {
            val result = runCatching {
                withContext(Dispatchers.IO) { XmlyHistory(container.client(identity)).records() }
            }
            result.onFailure { error ->
                AppLog.w("history", "load failed acct=${identity.take(8)}: ${describe(error)}")
            }
            val cloud = result.getOrNull()
            val pending = runCatching { container.historySync.pending(identity) }
                .getOrDefault(emptyList())
            // A failed cloud read still leaves the local queue visible.
            if (cloud != null || pending.isNotEmpty()) {
                _state.update { it.copy(history = mergeHistory(cloud ?: emptyList(), pending)) }
            }
            if (triggerFlush) scheduleHistoryFlush(identity, immediate = false)
        }
    }

    /** Cloud rows win when they are newer; queued rows fill the gaps. */
    private fun mergeHistory(
        cloud: List<HistoryRecord>,
        pending: List<HistoryRecord>,
    ): List<HistoryRecord> {
        if (pending.isEmpty()) return cloud
        val merged = LinkedHashMap<String, HistoryRecord>()
        for (record in cloud) merged[record.track.id] = record
        for (record in pending) {
            val existing = merged[record.track.id]
            if (existing == null || record.updatedAt > existing.updatedAt) {
                merged[record.track.id] = record
            }
        }
        return merged.values.sortedByDescending { it.updatedAt }
    }

    /** Reloads the cloud history after the app returns to the foreground. */
    fun onAppForegrounded() {
        viewModelScope.launch(Dispatchers.IO) { container.resetConnections() }
        refreshHistory()
        autoCheckUpdateSoon()
    }

    /**
     * Silent update check.
     *
     * YueTing is a private fork without its own release feed, so the automatic
     * check stays off: pointing it at the upstream project would offer builds
     * signed by another key, which Android refuses to install. Point
     * [Updater.OWNER] at this project's repository and remove this early
     * return to bring the feature back.
     */
    private fun autoCheckUpdateSoon() {
        return
    }

    // ------------------------------------------------------------------ offline

    /**
     * Starts a download and charges its listening time before the transfer.
     *
     * A billed episode costs its whole duration, exactly like the official client
     * prepays it, and the receipt is keyed by the task id so resuming the same
     * row never charges twice.
     */
    /**
     * Serializes the per-episode download charge.
     *
     * The ledger only allows one pending debit at a time: launching one
     * coroutine per row made every later row hit `usage_uncertain` and pause
     * itself, which is why a bulk download only ever finished one episode.
     */
    private val downloadBillingQueue =
        kotlinx.coroutines.channels.Channel<Track>(kotlinx.coroutines.channels.Channel.UNLIMITED)
    private var downloadBillingJob: Job? = null

    private fun enqueueDownloadBilling(tracks: List<Track>) {
        if (tracks.isEmpty()) return
        tracks.forEach { downloadBillingQueue.trySend(it) }
        if (downloadBillingJob?.isActive == true) return
        downloadBillingJob = viewModelScope.launch {
            for (track in downloadBillingQueue) {
                runCatching { billDownloadTrack(track) }.onFailure { error ->
                    val hard = (error as? XmlyException)?.code in HARD_BILLING_STOPS
                    AppLog.w(
                        "download",
                        "billing failed track=${track.id} hard=$hard ${describe(error)} ${accountTag()}",
                    )
                    // Only a real refusal (no balance / login / permission) holds
                    // a download back; a temporary quota hiccup must not turn a
                    // healthy download into a paused row.
                    if (hard) {
                        container.downloads.pause(track.id)
                        _state.update { it.copy(message = describe(error)) }
                    }
                }
            }
        }
    }

    private suspend fun billDownloadTrack(track: Track) {
        // Bill with the account that owns the download task, never a newly
        // switched account (prevents account_mismatch and wrong-account debits).
        val taskIdentity = container.downloads.tasks.value
            .firstOrNull { it.id == track.id }?.accountIdentity.orEmpty()
        val identity = taskIdentity.takeIf { it.isNotEmpty() && container.credentialsFor(it) != null }
            ?: container.activeAccount ?: return
        withContext(Dispatchers.IO) {
            val client = container.client(identity)
            val resolved = resolveOnceWithRetry(client, track.number, _state.value.quality)
            if (!resolved.requiresReward) return@withContext
            // The queue row may come from a shelf that omits the length;
            // the authorization payload always carries it.
            val billing = if (resolved.track.duration > 0) resolved else {
                val duration = track.duration
                if (duration <= 0) return@withContext
                com.makizhang.yueting.model.ResolvedAudio(
                    url = resolved.url,
                    headers = resolved.headers,
                    requiresReward = resolved.requiresReward,
                    track = Track(
                        rawId = track.number,
                        title = track.title,
                        artist = track.artist,
                        album = track.album,
                        albumId = track.albumKey,
                        duration = duration,
                        orderNo = track.orderNo,
                        episode = track.episode,
                        isPaid = track.isPaid,
                        isAuthorized = track.isAuthorized,
                        coverUrl = track.coverUrl,
                        intro = track.intro,
                        raw = track.raw,
                    ),
                    actualQuality = resolved.actualQuality,
                    accountIdentity = resolved.accountIdentity,
                )
            }
            container.ledger.settleForDownload(identity)
            container.ledger.prepay(
                identity = identity,
                taskId = track.id,
                audio = billing,
                userConfirmed = true,
            )
        }
    }

    /** Saves the download folder/naming preferences; a bad template is refused. */
    fun setDownloadOptions(options: com.makizhang.yueting.download.DownloadOptions) {
        val invalid = com.makizhang.yueting.download.DownloadOptions.validateTemplate(options.nameTemplate)
        if (invalid.isNotEmpty()) {
            AppLog.w("settings", "download options rejected template=${options.nameTemplate}: $invalid")
            _state.update { it.copy(message = invalid) }
            return
        }
        val format = if (options.format == com.makizhang.yueting.download.DownloadOptions.FORMAT_MP3) {
            com.makizhang.yueting.download.DownloadOptions.FORMAT_MP3
        } else {
            com.makizhang.yueting.download.DownloadOptions.FORMAT_ORIGINAL
        }
        val bitrate = options.mp3Bitrate.takeIf {
            it in com.makizhang.yueting.download.DownloadOptions.MP3_BITRATES
        } ?: 96
        val parallelism = options.parallelism.coerceIn(
            1,
            com.makizhang.yueting.download.DownloadManager.MAX_PARALLEL,
        )
        container.setDownloadOptions(
            albumFolder = options.albumFolder,
            nameTemplate = options.nameTemplate,
            parallelism = parallelism,
            format = format,
            mp3Bitrate = bitrate,
            embedTags = options.embedTags,
            embedCover = options.embedCover,
            downloadCover = options.downloadCover,
            absMetadata = options.absMetadata,
            safTree = options.safTree,
        )
        _state.update {
            it.copy(
                downloadAlbumFolder = options.albumFolder,
                downloadNameTemplate = options.nameTemplate,
                downloadSafTree = options.safTree,
                downloadParallelism = parallelism,
                downloadFormat = format,
                downloadMp3Bitrate = bitrate,
                downloadEmbedTags = options.embedTags,
                downloadEmbedCover = options.embedCover,
                downloadAlbumCoverFile = options.downloadCover,
                downloadAbsMetadata = options.absMetadata,
            )
        }
    }

    /** Persists the SAF folder pick without touching filename/template validation. */
    fun setDownloadSafTree(tree: String) {
        AppLog.i("settings", "download saf tree saved: ${tree.ifEmpty { "(default)" }}")
        container.setDownloadSafTree(tree)
        _state.update { it.copy(downloadSafTree = tree) }
    }

    /** Drops the streamed-audio cache; downloaded files are untouched. */
    fun clearAudioCache() {
        viewModelScope.launch {
            val freed = withContext(Dispatchers.IO) {
                val bytes = com.makizhang.yueting.player.AudioCache.sizeBytes(context)
                com.makizhang.yueting.player.AudioCache.clear(context)
                bytes
            }
            _state.update { it.copy(message = "已清除播放缓存（${formatBytes(freed)}）") }
        }
    }

    /**
     * Loads the raw listening-time payload for the developer page.
     *
     * The client only consumes two fields, so this dumps everything the service
     * returns (decrypted) to make a protocol change visible without guessing.
     */
    fun showQuotaDiagnostics() {
        val identity = container.activeAccount ?: run {
            _state.update { it.copy(message = "请先登录") }
            return
        }
        viewModelScope.launch {
            val text = runCatching {
                withContext(Dispatchers.IO) { container.client(identity).quotaDiagnostics() }
            }.getOrElse { describe(it) }
            _state.update { it.copy(diagnostics = text) }
        }
    }

    /**
     * Switches automatic download for one album.
     *
     * Turning it on records the current catalogue as the baseline, so only
     * episodes published afterwards are fetched.
     */
    fun setAutoDownload(albumId: String, enabled: Boolean) {
        val identity = container.activeAccount ?: return
        viewModelScope.launch {
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    container.autoDownloads.setEnabled(identity, albumId, confirmed = enabled)
                }
            }
            result.onFailure { error ->
                _state.update { it.copy(message = describe(error)) }
            }
            _state.update { state ->
                state.copy(
                    autoDownloadAlbums = runCatching { container.autoDownloads.albums(identity) }
                        .getOrDefault(state.autoDownloadAlbums),
                )
            }
        }
    }

    fun downloadTracks(tracks: List<Track>, quality: String? = null) {
        if (tracks.isEmpty()) return
        val known = _state.value.downloads.map { it.id }.toSet()
        val resumed = _state.value.downloads.count {
            it.id in tracks.map { t -> t.id } && it.state in setOf(
                com.makizhang.yueting.download.DownloadState.PAUSED,
                com.makizhang.yueting.download.DownloadState.FAILED,
            )
        }
        val added = tracks.count { it.id !in known }
        // Album page rows carry no album title; take it from the open album.
        val open = _state.value.album?.album
        val named = tracks.map { track ->
            if (track.album.isNotEmpty() || open == null || open.title.isEmpty() || track.albumKey != open.id) {
                track
            } else {
                Track(
                    rawId = track.number,
                    title = track.title,
                    artist = track.artist,
                    album = open.title,
                    albumId = track.albumKey,
                    duration = track.duration,
                    orderNo = track.orderNo,
                    episode = track.episode,
                    isPaid = track.isPaid,
                    isAuthorized = track.isAuthorized,
                    coverUrl = track.coverUrl,
                    intro = track.intro,
                    raw = track.raw,
                )
            }
        }
        container.downloads.enqueue(named, quality, container.activeAccount.orEmpty())
        // Charging happens once per row, before the first byte moves.
        enqueueDownloadBilling(named)
        _state.update {
            val text = when {
                added > 0 -> "已加入 $added 个下载任务"
                resumed > 0 -> "已继续下载 $resumed 个任务"
                else -> "这些剧集已在下载列表"
            }
            it.copy(message = text)
        }
    }

    /** Fills the album title when a catalogue row omits it. */
    private fun withAlbumTitle(track: Track, title: String): Track =
        if (track.album.isNotEmpty() || title.isEmpty()) {
            track
        } else {
            Track(
                rawId = track.number,
                title = track.title,
                artist = track.artist,
                album = title,
                albumId = track.albumKey,
                duration = track.duration,
                orderNo = track.orderNo,
                episode = track.episode,
                isPaid = track.isPaid,
                isAuthorized = track.isAuthorized,
                coverUrl = track.coverUrl,
                intro = track.intro,
                raw = track.raw,
            )
        }

    /**
     * Downloads an album, whole or only episodes [from]..[to] (1-based numbers).
     *
     * Pages are read in the catalogue's own 200-episode units, so "整本" on a
     * 2000-episode serial costs a few requests instead of loading all rows
     * into the album screen first.
     */
    fun downloadAlbum(albumId: String, from: Int? = null, to: Int? = null) {
        if (albumId.isEmpty()) return
        viewModelScope.launch {
            val client = runCatching { container.client(container.activeAccount) }.getOrNull()
                ?: return@launch
            _state.update { it.copy(message = "正在读取专辑剧集…") }
            var added = 0
            try {
                val firstPage = withContext(Dispatchers.IO) { client.album(albumId, page = 1) }
                val pageSize = firstPage.pageSize.coerceAtLeast(1)
                val total = firstPage.total.coerceAtLeast(firstPage.tracks.size)
                if (total <= 0) {
                    _state.update { it.copy(message = "专辑里还没有剧集") }
                    return@launch
                }
                val start = (from ?: 1).coerceAtLeast(1)
                val end = (to ?: total).coerceAtMost(total)
                if (end < start) {
                    _state.update { it.copy(message = "区间无效") }
                    return@launch
                }
                val title = firstPage.album.title.ifEmpty {
                    _state.value.album?.album?.title.orEmpty()
                }
                val firstNeeded = (start - 1) / pageSize + 1
                val lastNeeded = (end - 1) / pageSize + 1
                for (page in firstNeeded..lastNeeded) {
                    val data = if (page == 1) {
                        firstPage
                    } else {
                        withContext(Dispatchers.IO) { client.album(albumId, page = page) }
                    }
                    val tracks = data.tracks
                        .filter { track ->
                            val order = track.orderNo ?: track.episode ?: return@filter false
                            order in start..end
                        }
                        .map { track -> withAlbumTitle(track, title) }
                    if (tracks.isNotEmpty()) {
                        val known = _state.value.downloads.map { it.id }.toSet()
                        added += tracks.count { it.id !in known }
                        downloadTracks(tracks)
                    }
                    // Keep the paging gentle: this runs while the user browses.
                    delay(200)
                }
                _state.update {
                    it.copy(
                        message = if (added > 0) "已加入 $added 个下载任务" else "这些剧集已在下载列表",
                    )
                }
            } catch (error: Exception) {
                _state.update { it.copy(message = describe(error)) }
            }
        }
    }

    /** Downloads the album currently open in the album page. */
    fun downloadOpenAlbum(from: Int? = null, to: Int? = null) {
        val id = _state.value.album?.album?.id ?: return
        downloadAlbum(id, from, to)
    }

    /** Downloads the album of the episode that is playing. */
    fun downloadPlayingAlbum(from: Int? = null, to: Int? = null) {
        val id = _state.value.playing?.albumKey?.takeIf { it.isNotEmpty() } ?: return
        downloadAlbum(id, from, to)
    }

    /** Downloads only the episode that is playing. */
    fun downloadCurrentTrack() {
        _state.value.playing?.let { downloadTracks(listOf(it)) }
    }

    fun pauseDownload(id: String) = container.downloads.pause(id)

    fun resumeDownload(id: String) = container.downloads.resume(id)

    fun removeDownload(id: String) = container.downloads.remove(id)

    fun pauseDownloads(ids: List<String>) = container.downloads.pause(ids)

    fun resumeDownloads(ids: List<String>) = container.downloads.resume(ids)

    fun removeDownloads(ids: List<String>) = container.downloads.remove(ids)

    fun clearFinishedDownloads() {
        container.downloads.clearFinished()
        _state.update { it.copy(message = "已清理完成的下载") }
    }

    fun clearAllDownloads() {
        container.downloads.clearAll()
        _state.update { it.copy(message = "已清空所有下载") }
    }

    /**
     * Deletes rows from the cloud history.
     *
     * The service accepts one record per call, so they go out in order and the
     * list only drops the rows the service confirmed; on failure the rest stay
     * visible instead of pretending they are gone.
     */
    fun deleteHistory(records: List<HistoryRecord>) {
        if (records.isEmpty()) return
        val identity = container.activeAccount ?: return
        viewModelScope.launch {
            val removed = mutableSetOf<String>()
            var failure: String? = null
            withContext(Dispatchers.IO) {
                val history = XmlyHistory(container.client(identity))
                for (record in records) {
                    try {
                        history.delete(record)
                        removed += record.track.id
                    } catch (error: Exception) {
                        failure = describe(error)
                        break
                    }
                }
            }
            _state.update { current ->
                current.copy(
                    history = current.history.filterNot { it.track.id in removed },
                    message = failure ?: "已删除 ${removed.size} 条历史记录",
                )
            }
        }
    }

    /**
     * Sleep timer by minutes; null cancels it.
     *
     * The deadline is stored and compared by the position ticker instead of
     * being a sleeping coroutine: a delayed job is postponed by doze and would
     * fire long after the user expects it.
     */
    fun setSleepTimer(minutes: Int?) {
        if (minutes == null) {
            cancelSleepTimer()
            return
        }
        val deadline = System.currentTimeMillis() + minutes * 60_000L
        _state.update {
            it.copy(
                sleepAtMillis = deadline,
                sleepAtTrackEnd = false,
                message = "${minutes} 分钟后停止播放",
            )
        }
    }

    /** Stops after the current episode instead of at a fixed time. */
    fun setSleepAtTrackEnd() {
        _state.update {
            it.copy(sleepAtMillis = null, sleepAtTrackEnd = true, message = "本集播完后停止播放")
        }
    }

    fun cancelSleepTimer() {
        _state.update {
            if (it.sleepAtMillis == null && !it.sleepAtTrackEnd) {
                it
            } else {
                it.copy(sleepAtMillis = null, sleepAtTrackEnd = false, message = "已关闭定时")
            }
        }
    }

    /** Applies an expired sleep timer: true when playback was stopped. */
    private fun sleepTimerExpired(current: UiState): Boolean {
        val deadline = current.sleepAtMillis ?: return false
        if (System.currentTimeMillis() < deadline) return false
        pauseForSleep("定时关闭已触发")
        return true
    }

    /**
     * Pauses instead of tearing the player down.
     *
     * Stopping would clear the current episode, so the user would come back to
     * "尚未选择声音" and have to find the book again; pausing keeps the bar,
     * the queue and the position where they left off.
     */
    private fun pauseForSleep(message: String) {
        if (_state.value.isPlaying) {
            playback.toggle()
            syncProgress()
            persistSession()
            sessionStartedAt = System.currentTimeMillis()
            // Matches XMPlus: a sleep stop pauses the current download unless
            // the user asked downloads to keep running.
            if (!_state.value.continueDownloadAfterSleep) pauseCurrentDownload()
        }
        _state.update {
            it.copy(
                isPlaying = false,
                restoredSession = false,
                sleepAtMillis = null,
                sleepAtTrackEnd = false,
                message = message,
            )
        }
        ticker?.cancel()
    }

    /** Pauses the download of the episode that is playing, when it has one. */
    private fun pauseCurrentDownload() {
        val id = _state.value.playing?.id ?: return
        runCatching { container.downloads.pause(id) }
    }

    /**
     * Re-resolves the stream and resumes where it stopped.
     *
     * Half of the "it paused by itself" reports are a stream that stopped
     * answering: the signed URL had expired, or the connection dropped while
     * the screen was off. Re-resolving is what the user's own tap would do, so
     * it happens automatically; two failures in a row are reported instead of
     * retrying for ever.
     */
    private fun recoverPlayback(failure: com.makizhang.yueting.player.PlaybackController.Failure) {
        val current = _state.value
        val track = current.playing
        if (track == null) {
            _state.update { it.copy(message = failure.message) }
            return
        }
        if (recoverTrack != track.id) {
            recoverTrack = track.id
            recoverAttempts = 0
        }
        AppLog.w(
            "player",
            "player error track=${track.id} ${failure.message} pos=${failure.positionMs} " +
                "attempt=${recoverAttempts + 1}/$MAX_PLAYBACK_RECOVERIES",
        )
        if (recoverAttempts >= MAX_PLAYBACK_RECOVERIES) {
            // Out of retries: the next play must resolve the episode afresh,
            // not keep toggling the stale item that keeps failing.
            playbackNeedsResolve = true
            AppLog.w("player", "recovery budget exhausted track=${track.id}")
            _state.update { it.copy(message = failure.message) }
            return
        }
        recoverAttempts++
        _state.update { it.copy(message = "播放中断，正在恢复…") }
        val resumeAt = failure.positionMs
        // A short pause first: a socket that dropped for a second is back by
        // then, and re-resolving immediately would just fail again and use up
        // the budget.
        viewModelScope.launch {
            delay(RECOVERY_DELAY_MS)
            val latest = _state.value
            // The user may have moved on while this was waiting.
            if (latest.playing?.id != track.id || latest.isPlaying) return@launch
            val index = latest.queue.indexOfFirst { it.id == track.id }
            if (index >= 0) {
                playQueue(latest.queue, index, resumeAt)
            } else {
                play(track, resumeAt)
            }
        }
    }

    /** Clears the recovery budget once playback is healthy again. */
    private fun playbackRecovered() {
        recoverTrack = null
        recoverAttempts = 0
    }

    /**
     * Drops trust in the loaded media after the account changed.
     *
     * The queue is kept, but the next play resolves the episode again with the
     * new account. Without this a track refused while signed out stayed
     * unplayable until the user opened another book and came back.
     */
    private fun invalidatePlaybackResolution(reason: String) {
        AppLog.i("account", "invalidate playback resolution: $reason")
        recoverTrack = null
        recoverAttempts = 0
        playbackNeedsResolve = true
        if (_state.value.isPlaying) playback.pause()
    }

    /**
     * Retries the episode that failed with an auth error, once the account is
     * available again. This is what lets a fresh sign-in continue playback
     * without switching books or clearing the queue (XMPlus needs that detour
     * because its queue pins every track to the account that queued it).
     */
    private fun retryPendingAuthPlayback() {
        val id = pendingAuthTrackId ?: return
        if (container.activeAccount == null) return
        pendingAuthTrackId = null
        val at = pendingAuthPositionMs
        pendingAuthPositionMs = 0L
        viewModelScope.launch {
            delay(400)
            val latest = _state.value
            val index = latest.queue.indexOfFirst { it.id == id }
            AppLog.i("player", "retrying auth-failed track=$id index=$index at=$at ${accountTag()}")
            if (index >= 0) {
                playQueue(latest.queue, index, at)
            } else {
                val track = latest.queueAll.firstOrNull { it.id == id } ?: latest.playing?.takeIf { it.id == id }
                if (track != null) play(track, at) else AppLog.w("player", "pending track $id is gone from the queue")
            }
        }
    }

    private fun accountTag(): String =
        container.activeAccount?.let { "acct=${it.take(8)}" } ?: "acct=anonymous"

    /** Adds or removes the playing track from favourites. */
    fun toggleFavoriteOfPlaying() {
        val track = _state.value.playing ?: return
        setFavorite(track, track.id !in _state.value.favoriteIds)
    }

    fun togglePlayback() {
        val current = _state.value
        val restored = current.playing
        // Nothing is loaded right after a cold start, so the first tap has to
        // resolve the episode again instead of toggling an empty player. The
        // same applies after a failed resolve or an account change: the media
        // that is still loaded belongs to the previous state.
        if (restored != null && (playbackNeedsResolve || !playback.hasMedia())) {
            val at = _position.value.takeIf { it > 0 }
                ?: runCatching { container.playSession()?.positionMs }.getOrNull()
                ?: 0L
            val index = current.queue.indexOfFirst { it.id == restored.id }
            if (index >= 0) playQueue(current.queue, index, at) else play(restored, at)
            return
        }
        val wasPlaying = current.isPlaying
        playback.toggle()
        if (wasPlaying) {
            // Pausing ends one listening interval; resuming starts a new one.
            viewModelScope.launch(Dispatchers.IO) {
                runCatching { container.ledger.observe(playing = false, buffering = false) }
            }
            syncProgress()
            persistSession()
            sessionStartedAt = System.currentTimeMillis()
            if (current.pauseDownloadWithPlayback) pauseCurrentDownload()
        } else {
            meterDeviceState()
        }
    }

    fun seekTo(positionMs: Long) {
        playback.seekTo(positionMs)
        persistSession(positionMs)
        // The ticker is cancelled while paused, so the bar would freeze otherwise.
        publishPosition()
    }

    /**
     * Rebuilds the bar from the snapshot the previous run left behind.
     *
     * Nothing is loaded and nothing plays; the bar and the player page simply
     * show the episode that was interrupted, with its progress, so carrying on
     * is one tap instead of finding the book again.
     */
    private fun restoreSession() {
        val session = runCatching { container.playSession() }.getOrNull() ?: return
        // Whatever this process already has beats a snapshot from last time.
        if (_state.value.playing != null) return
        _state.update {
            it.copy(
                playing = session.track,
                playingTitle = session.track.title.ifEmpty { session.track.album },
                playingQuality = session.quality,
                queue = session.queue,
                queueAll = session.queue,
                queueIndex = session.index,
                durationMs = (session.track.duration * 1000).toLong().coerceAtLeast(0),
                restoredSession = true,
            )
        }
        _position.value = session.positionMs
        publishQueue()
        prefetchDanmaku(session.track.number)
        // The snapshot only stores a window around the episode (81 rows); widen
        // it again so the queue list reflects the whole album, not a slice
        // whose numbering no longer matches the real episodes.
        session.track.albumKey.takeIf { it.isNotEmpty() }?.let { ensureFullAlbumQueue(it) }
    }

    /** Writes the snapshot the next launch restores the bar from. */
    private fun persistSession(positionMs: Long = playback.currentPosition()) {
        val current = _state.value
        val track = current.playing ?: return
        if (current.queue.isEmpty()) return
        runCatching {
            container.savePlaySession(
                com.makizhang.yueting.data.PlaySession(
                    track = track,
                    queue = current.queue,
                    index = current.queueIndex.coerceIn(0, current.queue.lastIndex),
                    positionMs = positionMs.coerceAtLeast(0),
                    quality = current.playingQuality,
                ),
            )
        }
    }

    /** Current position snapshot for the progress bar. */
    private fun publishPosition() {
        if (!playback.hasMedia() && _state.value.restoredSession) return
        val position = playback.currentPosition()
        if (position != _position.value) _position.value = position
    }

    fun stopPlayback() {
        lastAdvanceAt = 0L
        resolvingPlayRequest = false
        outroSkippedTrackId = null
        extendQueueJob?.cancel()
        autoAdvanceJob?.cancel()
        autoAdvanceRetries = 0
        // Cancel any in-flight resolve so stopping cannot be undone by a late reply.
        playRequest++
        syncProgress()
        // Settling reports the last seconds, so it cannot run on the main thread.
        viewModelScope.launch(Dispatchers.IO) {
            runCatching { container.ledger.stopWatch() }
        }
        sessionTrack = null
        sessionStartedAt = 0
        sessionIdentity = null
        playback.stop()
        ticker?.cancel()
        extendQueueJob?.cancel()
        queueAlbumId = null
        queueAlbumTotal = 0
        _position.value = 0L
        runCatching { container.savePlaySession(null) }
        _state.update {
            it.copy(
                playing = null,
                restoredSession = false,
                queueLoading = false,
                danmakuComments = emptyList(),
                danmakuTrackNumber = "",
            )
        }
        PlaybackQueueBridge.publish(PlaybackQueueBridge.Snapshot(index = 0, size = 0))
        PlaybackQueueBridge.notifyTransitionFinished()
    }

    // ---------------------------------------------------------------- settings

    fun setQuality(quality: String) {
        runCatching { container.setPlaybackQuality(quality) }
        _state.update { it.copy(quality = quality) }
    }

    fun setSkipTrim(
        enabled: Boolean = _state.value.skipTrimEnabled,
        intro: Int = _state.value.introSkipSeconds,
        outro: Int = _state.value.outroSkipSeconds,
        mode: String = _state.value.skipTrimMode,
    ) {
        val head = intro.coerceIn(0, com.makizhang.yueting.data.MAX_SKIP_SECONDS)
        val tail = outro.coerceIn(0, com.makizhang.yueting.data.MAX_SKIP_SECONDS)
        val trimmed = mode.ifEmpty { com.makizhang.yueting.player.SmartSkip.MODE_SMART }
        runCatching { container.setSkipTrim(enabled, head, tail, trimmed) }
        val activeAlbum = _state.value.playing?.albumKey.orEmpty()
        val hasOfficial = activeAlbum.isNotEmpty() && skipSegmentCache[activeAlbum]?.hasAnySkip == true
        com.makizhang.yueting.player.SmartSkip.setMode(trimmed)
        // When official recommended timestamps exist for this album, use exact
        // seek/advance rather than silence chopping.
        com.makizhang.yueting.player.SmartSkip.setEnabled(enabled && !hasOfficial)
        _state.update {
            it.copy(
                skipTrimEnabled = enabled,
                skipTrimMode = trimmed,
                introSkipSeconds = head,
                outroSkipSeconds = tail,
            )
        }
        if (enabled && trimmed == com.makizhang.yueting.player.SmartSkip.MODE_SMART && activeAlbum.isNotEmpty() && !hasOfficial) {
            viewModelScope.launch {
                val seg = ensureSkipSegment(activeAlbum)
                applyRecommendedSkipState(activeAlbum, seg)
            }
        }
    }

    fun setUpdateMirror(mirror: String) {
        runCatching { container.setUpdateMirror(mirror) }
        _state.update { it.copy(updateMirror = mirror, updateResult = null, updateUrl = null) }
    }

    /** Probes the project's GitHub releases for a newer build. */
    /**
     * Looks for a newer release.
     *
     * @param silent automatic check on start-up: no busy indicator, and a
     * failure stays invisible instead of reporting a network problem.
     */
    fun checkUpdate(silent: Boolean = false) {
        if (updateCheckInFlight) return
        updateCheckInFlight = true
        if (!silent) _state.update { it.copy(updateChecking = true, updateResult = null, updateUrl = null) }
        val mirror = _state.value.updateMirror
        val current = runCatching {
            context.packageManager.getPackageInfo(context.packageName, 0).versionName ?: "0"
        }.getOrDefault("0")
        viewModelScope.launch {
            val outcome = runCatching {
                withContext(Dispatchers.IO) { com.makizhang.yueting.updater.Updater.latest(current, mirror) }
            }
            val release = outcome.getOrNull()
            // A network failure must not burn the window, otherwise one bad
            // launch hides every later release for half a day.
            if (outcome.isSuccess) container.setUpdateCheckedAt(System.currentTimeMillis())
            _state.update {
                it.copy(
                    updateChecking = false,
                    updateResult = when {
                        release != null -> {
                            val suffix = if (release.notes.isBlank()) "" else "\n\n" + release.notes
                            "发现新版本 ${release.tag}" + suffix
                        }

                        outcome.isSuccess -> "已是最新版本"
                        // A silent check never reports its own failure.
                        silent -> it.updateResult
                        else -> outcome.exceptionOrNull()?.message ?: "检查失败"
                    },
                    updateUrl = release?.apkUrl ?: release?.pageUrl,
                    updateProgress = -1,
                    updateReady = false,
                    updatePrompt = release != null && release.tag != suppressedUpdateTag,
                    updatePromptTag = release?.tag,
                    updateNotes = release?.notes?.takeIf { it.isNotBlank() },
                )
            }
            pendingRelease = release
            pendingFile = null
            updateCheckInFlight = false
        }
    }

    fun clearUpdateResult() = _state.update {
        it.copy(updateResult = null, updateUrl = null, updateProgress = -1, updateReady = false)
    }

    private var pendingRelease: com.makizhang.yueting.updater.Updater.Release? = null
    private var pendingFile: java.io.File? = null

    /**
     * Downloads the new APK in-app and verifies its SHA-256 against the release's
     * SHA256SUMS before the installer ever sees it.
     */
    /**
     * Turns the start-up probe on or off.
     *
     * Re-enabling clears the throttle so the next launch checks right away
     * instead of waiting out the previous window.
     */
    fun setAutoCheckUpdate(enabled: Boolean) {
        container.setAutoCheckUpdate(enabled)
        if (enabled) {
            // Switching back on is a request to look now, not in twelve hours.
            container.setUpdateCheckedAt(0L)
            autoCheckUpdateSoon()
        }
        _state.update {
            it.copy(
                autoCheckUpdate = enabled,
                message = if (enabled) "已开启自动检查更新" else "已关闭自动检查更新",
            )
        }
    }

    fun dismissUpdatePrompt() {
        suppressedUpdateTag = _state.value.updatePromptTag
        _state.update { it.copy(updatePrompt = false, updatePromptTag = null) }
    }

    /**
     * Reorders the 听书 chips.
     *
     * The order is persisted immediately: the sheet is a live editor, so there
     * is no separate "save" step the user could close without applying.
     */
    fun setListeningTabOrder(order: List<String>) {
        val normalized = ListeningTabs.normalize(order)
        container.setListeningTabOrder(normalized)
        _state.update { it.copy(listeningTabOrder = normalized) }
    }

    fun downloadUpdate() {
        val release = pendingRelease ?: return
        if (_state.value.updateProgress >= 0) return
        _state.update { it.copy(updateProgress = 0, updateReady = false) }
        viewModelScope.launch {
            val outcome = withContext(Dispatchers.IO) {
                com.makizhang.yueting.updater.Updater.download(
                    context = context,
                    release = release,
                    mirror = container.updateMirror(),
                ) { percent ->
                    _state.update { state ->
                        if (state.updateProgress == percent) state else state.copy(updateProgress = percent)
                    }
                }
            }
            when (outcome) {
                is com.makizhang.yueting.updater.Updater.Download.Done -> {
                    pendingFile = outcome.file
                    _state.update {
                        it.copy(
                            updateReady = true,
                            updateProgress = 100,
                            updateResult = if (outcome.verified) {
                                "已下载并通过 SHA-256 校验，点「安装」继续。"
                            } else {
                                "已下载，但该版本没有提供校验值，无法确认文件完整。"
                            },
                        )
                    }
                }

                is com.makizhang.yueting.updater.Updater.Download.Failed -> {
                    _state.update { it.copy(updateProgress = -1, updateResult = outcome.message) }
                }
            }
        }
    }

    /** Hands the verified file to the system installer. */
    fun installUpdate() {
        val file = pendingFile ?: return
        val opened = runCatching {
            com.makizhang.yueting.updater.Updater.install(context, file)
        }.getOrElse { failure ->
            _state.update { it.copy(updateResult = "无法启动安装：" + (failure.message ?: "未知错误")) }
            return
        }
        if (!opened) {
            _state.update {
                it.copy(updateResult = "请在系统设置里允许 YueTing 安装应用，然后回来再点一次「安装」。")
            }
        }
    }

    fun openLink(url: String) = com.makizhang.yueting.updater.Updater.open(context, url)

    /**
     * Copies the account's login cookie so it can be pasted into another device.
     *
     * Marked sensitive so the system does not preview the token on screen.
     */
    fun copyCookie(identity: String) {
        viewModelScope.launch {
            try {
                val text = withContext(Dispatchers.IO) { container.exportCookie(identity) }
                val clipboard = context.getSystemService(android.content.Context.CLIPBOARD_SERVICE)
                    as android.content.ClipboardManager
                val clip = android.content.ClipData.newPlainText("YueTing 登录信息", text).apply {
                    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU) {
                        description.extras = android.os.PersistableBundle().apply {
                            putBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE, true)
                        }
                    }
                }
                clipboard.setPrimaryClip(clip)
                _state.update {
                    it.copy(message = "已复制登录信息，可粘贴到其他设备的 Cookie 导入")
                }
            } catch (error: Exception) {
                _state.update { it.copy(message = describe(error)) }
            }
        }
    }

    /** Applies the volume immediately and remembers it for the next track. */
    fun setVolume(volume: Float) {
        val level = volume.coerceIn(0f, 1f)
        runCatching { container.setPlayVolume(level) }
        playback.setVolume(level)
        _state.update { it.copy(playVolume = level) }
    }

    fun setDynamicColor(enabled: Boolean) {
        runCatching { container.setDynamicColor(enabled) }
        _state.update { it.copy(dynamicColor = enabled) }
    }

    // -------------------------------------------------------------------- user

    /** Opens an anchor homepage; needs no session. */
    fun openUser(uid: String) {
        if (uid.isEmpty()) return
        _state.update { it.copy(userPage = null, userLoading = true, userError = null) }
        viewModelScope.launch {
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    XmlyExperience(container.client(container.activeAccount)).userPage(uid)
                }
            }
            _state.update {
                it.copy(
                    userPage = result.getOrNull(),
                    userLoading = false,
                    userError = result.exceptionOrNull()?.let { error -> describe(error) },
                )
            }
        }
    }

    fun closeUser() {
        _state.update { it.copy(userPage = null, userLoading = false, userError = null) }
    }

    // ------------------------------------------------------------------ social

    /** Opens the 我的 sheet for [kind] and fetches its list. */
    fun openSocial(kind: String) {
        _state.update {
            it.copy(socialKind = kind, socialUsers = emptyList(), socialLoading = kind == "following" || kind == "fans")
        }
        if (kind != "following" && kind != "fans") return
        val uid = _state.value.accounts.firstOrNull { it.active }?.uid
            ?: _state.value.accounts.firstOrNull { it.primary }?.uid
            ?: return
        viewModelScope.launch {
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    val experience = XmlyExperience(container.client(container.activeAccount))
                    if (kind == "following") experience.following(uid) else experience.fans(uid)
                }
            }
            _state.update {
                it.copy(
                    socialUsers = result.getOrDefault(emptyList()),
                    socialLoading = false,
                    message = result.exceptionOrNull()?.let { error -> describe(error) },
                )
            }
        }
    }

    fun closeSocial() {
        _state.update { it.copy(socialKind = null, socialUsers = emptyList(), socialLoading = false) }
    }

    // ------------------------------------------------------------------ backup

    fun exportBackup(uri: android.net.Uri, includeCredentials: Boolean) {
        viewModelScope.launch {
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    com.makizhang.yueting.data.BackupManager(container)
                        .export(context.contentResolver, uri, includeCredentials)
                }
            }
            _state.update {
                it.copy(
                    message = result.fold(
                        onSuccess = { bytes -> "已导出备份（${bytes / 1024} KB）" },
                        onFailure = { error -> "导出失败：${describe(error)}" },
                    ),
                )
            }
        }
    }

    fun importBackup(uri: android.net.Uri) {
        viewModelScope.launch {
            val result = runCatching {
                withContext(Dispatchers.IO) {
                    com.makizhang.yueting.data.BackupManager(container)
                        .import(context.contentResolver, uri)
                }
            }
            result.onSuccess {
                refreshAccounts()
                refreshBookmarks()
                refreshListening()
            }
            _state.update {
                it.copy(
                    accounts = container.accounts(),
                    message = result.fold(
                        onSuccess = { value -> "已恢复备份（${value.accounts} 个账号）" },
                        onFailure = { error -> "恢复失败：${describe(error)}" },
                    ),
                    seedColor = container.seedColor(),
                    quality = container.playbackQuality(),
                    playVolume = container.playVolume(),
                    textScale = container.textScale(),
                    playerShortcuts = normalizeShortcuts(
                        container.playerShortcuts() ?: PlayerShortcut.default.map { it.id },
                    ),
                    syncHistory = container.syncHistory(),
                    pauseDownloadWithPlayback = container.pauseDownloadWithPlayback(),
                    continueDownloadAfterSleep = container.continueDownloadAfterSleep(),
            updateMirror = container.updateMirror(),
                    skipTrimEnabled = container.skipTrimEnabled(),
                    skipTrimMode = container.skipTrimMode(),
                    introSkipSeconds = container.introSkipSeconds(),
                    outroSkipSeconds = container.outroSkipSeconds(),
                    danmakuEnabled = container.danmakuEnabled(),
                )
            }
        }
    }

    fun setSeedColor(argb: Int) {
        runCatching { container.setSeedColor(argb) }
        _state.update { it.copy(seedColor = argb) }
    }

    /** Extra text scale on top of the system font scale. */
    fun setTextScale(scale: Float) {
        val clamped = scale.coerceIn(0.8f, 1.3f)
        runCatching { container.setTextScale(clamped) }
        _state.update { it.copy(textScale = clamped) }
    }

    /** Pinned player actions; unknown ids are dropped and at most four are kept. */
    fun setPlayerShortcuts(ids: List<String>) {
        val normalized = normalizeShortcuts(ids)
        runCatching { container.setPlayerShortcuts(normalized) }
        _state.update { it.copy(playerShortcuts = normalized) }
    }

    private fun normalizeShortcuts(ids: List<String>): List<String> =
        PlayerShortcut.normalize(ids).map { it.id }

    fun setSyncHistory(enabled: Boolean) {
        runCatching { container.setSyncHistory(enabled) }
        _state.update { it.copy(syncHistory = enabled) }
        // Turning it back on should upload what was queued while it was off.
        if (enabled) {
            container.activeAccount?.let { scheduleHistoryFlush(it, immediate = false) }
        }
    }

    fun setPauseDownloadWithPlayback(enabled: Boolean) {
        runCatching { container.setPauseDownloadWithPlayback(enabled) }
        _state.update { it.copy(pauseDownloadWithPlayback = enabled) }
    }

    fun setContinueDownloadAfterSleep(enabled: Boolean) {
        runCatching { container.setContinueDownloadAfterSleep(enabled) }
        _state.update { it.copy(continueDownloadAfterSleep = enabled) }
    }

    /**
     * Pushes the current position of [sessionTrack] to the cloud history.
     * Called on pause, track change, and from the ticker, so a killed process
     * loses at most one interval of progress.
     */
    /** Re-reads the locally remembered album positions. */
    private fun refreshPositions() {
        val grouped = runCatching {
            container.positions()
                .mapNotNull { com.makizhang.yueting.model.PlayPosition.fromJson(it) }
                .groupBy { it.albumKey }
                .mapValues { (_, rows) -> rows.sortedByDescending { it.at } }
        }.getOrDefault(emptyMap())
        _state.update { it.copy(albumPositions = grouped) }
    }

    private fun syncProgress() {
        val track = sessionTrack ?: return
        val started = sessionStartedAt
        if (started <= 0) return
        val position = playback.currentPosition() / 1000.0
        val endedAt = System.currentTimeMillis()
        // Written before the network call so a failed sync still keeps the place
        // reachable from this device.
        runCatching { container.rememberPosition(track, position) }
        refreshPositions()
        // The user can switch the cloud upload off; local resume still works.
        if (!_state.value.syncHistory) return
        val identity = sessionIdentity ?: container.activeAccount ?: return
        // Durable first: a timeout or a crash must not lose the snapshot. The
        // upload then runs with retries instead of being fired once and forgotten.
        runCatching {
            container.historySync.record(identity, track, position, started.coerceAtLeast(1), endedAt)
        }
        scheduleHistoryFlush(identity)
    }

    /** One history upload pass at a time, so retries never pile up. */
    private var historyFlushJob: Job? = null
    private var historyFlushFailures = 0

    /**
     * Uploads queued progress, backing off while the service is unavailable.
     *
     * The first pass runs immediately; each failure waits longer, up to five
     * minutes, and the next play or foreground event restarts the schedule.
     * Errors stay out of the UI: playback must never be interrupted by a
     * history upload.
     */
    private fun scheduleHistoryFlush(identity: String, immediate: Boolean = true) {
        if (!_state.value.syncHistory) return
        if (historyFlushJob?.isActive == true) return
        historyFlushFailures = 0
        historyFlushJob = viewModelScope.launch {
            var delayMs = if (immediate) 0L else FIRST_HISTORY_RETRY_MS
            while (isActive) {
                if (delayMs > 0) delay(delayMs)
                val result = withContext(Dispatchers.IO) {
                    runCatching { container.historySync.flush(identity) }
                }
                result.onFailure { error ->
                    AppLog.w("history", "flush failed acct=${identity.take(8)}: ${describe(error)}")
                }
                val remaining = result.getOrDefault(-1)
                if (remaining <= 0) {
                    historyFlushFailures = 0
                    if (remaining == 0) loadHistory(triggerFlush = false)
                    return@launch
                }
                historyFlushFailures++
                AppLog.w(
                    "history",
                    "flush pending=$remaining attempt=$historyFlushFailures acct=${identity.take(8)}",
                )
                if (historyFlushFailures >= MAX_HISTORY_ATTEMPTS) return@launch
                delayMs = (FIRST_HISTORY_RETRY_MS shl (historyFlushFailures - 1).coerceAtMost(4))
                    .coerceAtMost(MAX_HISTORY_RETRY_MS)
            }
        }
    }

    /**
     * Where the configured intro trim lands, or 0 when it is off.
     *
     * [trackSeconds] is the catalogue duration, which is known before playback
     * starts; the running player has no duration yet at that point.
     */
    private suspend fun ensureSkipSegment(albumId: String): AlbumSkipSegment? {
        if (albumId.isEmpty()) return null
        skipSegmentCache[albumId]?.let { return it }
        if (albumId in skipSegmentMissing) return null
        val fetched = runCatching {
            withContext(Dispatchers.IO) {
                container.client(container.activeAccount).skipSegment(albumId)
            }
        }.getOrNull()
        if (fetched != null && fetched.hasAnySkip) {
            skipSegmentCache[albumId] = fetched
            return fetched
        }
        if (fetched != null) {
            skipSegmentMissing.add(albumId)
        }
        return null
    }

    private fun applyRecommendedSkipState(albumId: String, segment: AlbumSkipSegment?) {
        val hasOfficial = segment?.hasAnySkip == true
        val current = _state.value
        if (current.skipTrimEnabled && current.skipTrimMode == com.makizhang.yueting.player.SmartSkip.MODE_SMART) {
            com.makizhang.yueting.player.SmartSkip.setEnabled(!hasOfficial)
        }
        _state.update {
            it.copy(
                recommendedAlbumId = albumId,
                recommendedIntroSeconds = if (hasOfficial) (segment!!.effectiveHeadMs / 1000) else null,
                recommendedOutroSeconds = if (hasOfficial) (segment!!.effectiveTailMs / 1000) else null,
            )
        }
    }

    private fun introSeekMs(trackSeconds: Double, albumId: String = _state.value.playing?.albumKey.orEmpty()): Long {
        val current = _state.value
        if (!current.skipTrimEnabled) return 0L
        val introMs = when (current.skipTrimMode) {
            com.makizhang.yueting.player.SmartSkip.MODE_MANUAL -> current.introSkipSeconds * 1000L
            else -> skipSegmentCache[albumId]?.effectiveHeadMs?.toLong() ?: 0L
        }
        if (introMs <= 0L) return 0L
        val basis = if (trackSeconds > 1) (trackSeconds * 1000).toLong() else current.durationMs
        return if (basis > 0) introMs.coerceAtMost((basis - 2000L).coerceAtLeast(0L)) else introMs
    }

    private fun startTicker() {
        if (ticker?.isActive == true) return
        ticker = viewModelScope.launch {
            var sinceSync = 0
            var sinceMeter = 0
            while (isActive) {
                val position = playback.currentPosition()
                if (position != _position.value) _position.value = position
                // The ledger samples wall time, not the position: a seek must
                // never become billable seconds. Recording is in memory; saving
                // to disk and reporting happen every few seconds.
                meterDeviceState(save = sinceMeter >= METER_TICKS)
                if (sinceMeter >= METER_TICKS) sinceMeter = 0 else sinceMeter++
                val current = _state.value
                if (sleepTimerExpired(current)) return@launch
                val duration = current.durationMs
                val outro = if (!current.skipTrimEnabled) {
                    0L
                } else if (current.skipTrimMode == com.makizhang.yueting.player.SmartSkip.MODE_MANUAL) {
                    current.outroSkipSeconds * 1000L
                } else {
                    val albumKey = current.playing?.albumKey.orEmpty()
                    skipSegmentCache[albumKey]?.effectiveTailMs?.toLong() ?: 0L
                }
                val playingId = current.playing?.id
                val now = System.currentTimeMillis()
                if (
                    outro > 0 &&
                    duration > outro + 2000L &&
                    position >= duration - outro &&
                    !resolvingPlayRequest &&
                    playingId != null &&
                    playingId != outroSkippedTrackId &&
                    now - lastPlayStartedAt >= 1500L &&
                    now - lastAdvanceAt >= 2000L
                ) {
                    // Skip the credits by rolling to the next episode once per track.
                    outroSkippedTrackId = playingId
                    val (list, base) = activeQueueAndIndex(current)
                    if (base < list.lastIndex) {
                        lastAdvanceAt = now
                        playQueue(list, base + 1, autoAdvance = true)
                    } else {
                        playback.toggle()
                    }
                }
                sinceSync += 500
                if (sinceSync >= 60_000) {
                    sinceSync = 0
                    syncProgress()
                    persistSession(position)
                }
                delay(500)
            }
        }
    }

    // ------------------------------------------------- listening / subscriptions

    fun refreshListening() {
        if (!_state.value.signedIn) {
            _state.update { it.copy(subscriptions = emptyList(), updates = emptyList(), history = emptyList(), favorites = emptyList()) }
            return
        }
        // What is already on screen decides how loudly a failure is reported.
        val before = _state.value
        _state.update { it.copy(listeningLoading = true, listeningError = null) }
        viewModelScope.launch {
            val identity = container.activeAccount
            if (identity == null) {
                // Without this the spinner stays up for ever on a half-signed-in state.
                _state.update { it.copy(listeningLoading = false, listeningError = "登录信息已失效") }
                return@launch
            }
            val experience = XmlyExperience(container.client(identity))
            val historyClient = XmlyHistory(container.client(identity))
            // The four sections are independent, so they share one round trip
            // window instead of queueing behind each other.
            val (subscriptions, updates, records, favorites) = coroutineScope {
                val subs = async(Dispatchers.IO) { runCatching { experience.subscriptions(1) } }
                val feed = async(Dispatchers.IO) { runCatching { experience.updates() } }
                val history = async(Dispatchers.IO) { runCatching { historyClient.records() } }
                val favs = async(Dispatchers.IO) { runCatching { experience.favorites(1) } }
                ListeningLoad(subs.await(), feed.await(), history.await(), favs.await())
            }
            // Naming the section makes a failure actionable instead of a bare
            // "首页数据无效" over a screen that mostly loaded.
            // A shelf that already has rows keeps them when only the refresh
            // failed, so the red banner is reserved for a section that would
            // otherwise be empty. The transient service error (ret=-1) was
            // painting a scary bar over perfectly usable cached lists.
            val cached = mapOf(
                "订阅" to before.subscriptions.isNotEmpty(),
                "更新" to before.updates.isNotEmpty(),
                "历史" to before.history.isNotEmpty(),
                "收藏" to before.favorites.isNotEmpty(),
            )
            val failed = listOf(
                "订阅" to subscriptions,
                "更新" to updates,
                "历史" to records,
                "收藏" to favorites,
            ).filter { it.second.isFailure }
            val failure = failed.firstOrNull { cached[it.first] != true }
                ?.let { (label, result) -> "${label}加载失败：${describe(result.exceptionOrNull()!!)}" }
            val kept = if (failure == null && failed.isNotEmpty()) {
                failed.joinToString("、") { it.first } + "刷新失败，显示的是上次结果"
            } else {
                null
            }
            _state.update { state ->
                state.copy(
                    subscriptions = subscriptions.getOrNull()?.items ?: state.subscriptions,
                    moreSubscriptions = subscriptions.getOrNull()?.hasMore ?: state.moreSubscriptions,
                    subscriptionPage = if (subscriptions.isSuccess) 1 else state.subscriptionPage,
                    updates = updates.getOrNull()?.items ?: state.updates,
                    moreUpdates = updates.getOrNull()?.hasMore ?: state.moreUpdates,
                    nextTimeline = updates.getOrNull()?.nextTimeline ?: state.nextTimeline,
                    history = records.getOrNull()?.let { cloud ->
                        val pending = runCatching { container.historySync.pending(identity) }
                            .getOrDefault(emptyList())
                        mergeHistory(cloud, pending)
                    } ?: state.history,
                    favorites = favorites.getOrNull()?.items ?: state.favorites,
                    moreFavorites = favorites.getOrNull()?.hasMore ?: state.moreFavorites,
                    favoritePage = if (favorites.isSuccess) 1 else state.favoritePage,
                    favoriteIds = favorites.getOrNull()?.items?.map { track -> track.id }?.toSet()
                        ?: state.favoriteIds,
                    listeningLoading = false,
                    listeningError = failure,
                    message = kept ?: state.message,
                )
            }
            fillSubscriptionTotals()
        }
    }

    /**
     * Fills in the episode counts the subscription feed never returns.
     *
     * Each album costs one light detail request, four at a time, and only for
     * albums still missing a count, so the shelf asks once and remembers.
     */
    fun fillSubscriptionTotals() {
        val snapshot = _state.value
        val identity = container.activeAccount ?: return
        val missing = snapshot.subscriptions
            .map { it.album }
            .filter { it.total <= 0 && it.id !in snapshot.subscriptionTotals }
            .map { it.id }
            .distinct()
            .take(MAX_SUBSCRIPTION_TOTALS)
        if (missing.isEmpty()) return
        viewModelScope.launch {
            val found = LinkedHashMap<String, Int>()
            withContext(Dispatchers.IO) {
                val client = container.client(identity)
                for (chunk in missing.chunked(4)) {
                    chunk.map { id ->
                        async {
                            id to runCatching { client.albumTrackCount(id) }.getOrDefault(0)
                        }
                    }.awaitAll().forEach { (id, count) -> if (count > 0) found[id] = count }
                }
            }
            if (found.isNotEmpty()) {
                _state.update { it.copy(subscriptionTotals = it.subscriptionTotals + found) }
            }
        }
    }

    fun loadMoreSubscriptions() {
        val current = _state.value
        if (!current.moreSubscriptions || current.listeningLoading) return
        val page = current.subscriptionPage + 1
        viewModelScope.launch {
            runCatching {
                val identity = container.activeAccount ?: throw XmlyException("login_required", "请先登录")
                withContext(Dispatchers.IO) { XmlyExperience(container.client(identity)).subscriptions(page) }
            }.onSuccess { result ->
                _state.update {
                    it.copy(
                        subscriptions = it.subscriptions + result.items.filterNot { item ->
                            it.subscriptions.any { known -> known.album.id == item.album.id }
                        },
                        moreSubscriptions = result.hasMore,
                        subscriptionPage = page,
                    )
                }
            }.onFailure { error -> _state.update { it.copy(message = describe(error)) } }
        }
    }

    fun loadMoreUpdates() {
        val current = _state.value
        val before = current.nextTimeline ?: return
        if (!current.moreUpdates || current.listeningLoading) return
        viewModelScope.launch {
            runCatching {
                val identity = container.activeAccount ?: throw XmlyException("login_required", "请先登录")
                withContext(Dispatchers.IO) { XmlyExperience(container.client(identity)).updates(before = before) }
            }.onSuccess { result ->
                _state.update {
                    it.copy(
                        updates = it.updates + result.items.filterNot { item ->
                            it.updates.any { known -> known.track.id == item.track.id }
                        },
                        moreUpdates = result.hasMore,
                        nextTimeline = result.nextTimeline,
                    )
                }
            }.onFailure { error -> _state.update { it.copy(message = describe(error)) } }
        }
    }

    fun loadMoreFavorites() {
        val current = _state.value
        if (!current.moreFavorites || current.listeningLoading) return
        val page = current.favoritePage + 1
        viewModelScope.launch {
            runCatching {
                val identity = container.activeAccount ?: throw XmlyException("login_required", "请先登录")
                withContext(Dispatchers.IO) { XmlyExperience(container.client(identity)).favorites(page) }
            }.onSuccess { result ->
                _state.update {
                    it.copy(
                        favorites = it.favorites + result.items.filterNot { track ->
                            it.favorites.any { known -> known.id == track.id }
                        },
                        favoriteIds = it.favoriteIds + result.items.map { track -> track.id },
                        moreFavorites = result.hasMore,
                        favoritePage = page,
                    )
                }
            }.onFailure { error -> _state.update { it.copy(message = describe(error)) } }
        }
    }

    fun setFavorite(track: Track, favorite: Boolean) {
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    val identity = container.activeAccount ?: throw XmlyException("login_required", "请先登录")
                    XmlyExperience(container.client(identity)).setFavorite(track, favorite)
                }
                _state.update {
                    it.copy(
                        favorites = if (favorite) it.favorites + track else it.favorites.filterNot { row -> row.id == track.id },
                        favoriteIds = if (favorite) it.favoriteIds + track.id else it.favoriteIds - track.id,
                        message = if (favorite) "已收藏" else "已取消收藏",
                    )
                }
            } catch (error: Exception) {
                _state.update { it.copy(message = describe(error)) }
            }
        }
    }

    fun setSubscribed(albumId: String, subscribed: Boolean) {
        val openPage = _state.value.album?.takeIf { it.album.id == albumId }
        val open = openPage?.album
        val anchorUid = (open?.raw?.get("uid")
            ?: open?.raw?.get("anchorUid")
            ?: openPage?.tracks?.firstOrNull()?.raw?.get("uid"))
            ?.toString()
            ?.substringBefore('.')
            ?.takeIf { it.isNotEmpty() && it.all(Char::isDigit) && it != "0" }
        viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) {
                    val identity = container.activeAccount ?: throw XmlyException("login_required", "请先登录")
                    XmlyExperience(container.client(identity)).setSubscribed(albumId, subscribed, anchorUid)
                }
                // Subscribing used to leave the list untouched, so the album page
                // kept reading "not subscribed" until the whole app reloaded.
                _state.update { state ->
                    val rows = if (subscribed) {
                        if (state.subscriptions.any { it.album.id == albumId }) {
                            state.subscriptions
                        } else {
                            listOf(
                                SubscriptionItem(
                                    album = open ?: Album(rawId = albumId),
                                    latestTitle = "",
                                    unreadCount = 0,
                                    updatedAt = System.currentTimeMillis(),
                                ),
                            ) + state.subscriptions
                        }
                    } else {
                        state.subscriptions.filterNot { it.album.id == albumId }
                    }
                    state.copy(
                        subscriptions = rows,
                        message = if (subscribed) "已订阅" else "已取消订阅",
                    )
                }
                refreshSubscriptions(if (subscribed) open else null)
            } catch (error: Exception) {
                _state.update { it.copy(message = describe(error)) }
            }
        }
    }

    /**
     * Re-reads the first subscription page so the optimistic row is replaced.
     *
     * [keep] survives the merge: a new subscription can fall outside the first
     * page, and dropping it there would flip the album back to "not subscribed".
     */
    private suspend fun refreshSubscriptions(keep: Album? = null) {
        val identity = container.activeAccount ?: return
        runCatching {
            withContext(Dispatchers.IO) { XmlyExperience(container.client(identity)).subscriptions(1) }
        }.onSuccess { page ->
            val items = if (keep != null && page.items.none { it.album.id == keep.id }) {
                listOf(SubscriptionItem(keep, "", 0, System.currentTimeMillis())) + page.items
            } else {
                page.items
            }
            _state.update {
                it.copy(subscriptions = items, moreSubscriptions = page.hasMore, subscriptionPage = 1)
            }
        }
    }

    // ---------------------------------------------------------------- bookmarks

    fun refreshBookmarks() = _state.update { it.copy(bookmarks = container.bookmarks()) }

    /** Saves the current playback position as a bookmark. */
    fun saveBookmark(note: String = "") {
        val track = _state.value.playing ?: return
        val position = playback.currentPosition()
        runCatching {
            val list = container.addBookmark(track, position, note)
            _state.update { it.copy(bookmarks = list, message = "已保存书签") }
        }.onFailure { error -> _state.update { it.copy(message = describe(error)) } }
    }

    fun updateBookmarkNote(trackId: String, note: String) {
        runCatching {
            val list = container.updateBookmarkNote(trackId, note)
            _state.update { it.copy(bookmarks = list) }
        }.onFailure { error -> _state.update { it.copy(message = describe(error)) } }
    }

    fun removeBookmark(trackId: String) {
        runCatching {
            val list = container.removeBookmark(trackId)
            _state.update { it.copy(bookmarks = list, message = "已删除书签") }
        }.onFailure { error -> _state.update { it.copy(message = describe(error)) } }
    }

    // ----------------------------------------------------------------- account

    fun signIn(raw: String) {
        viewModelScope.launch {
            try {
                val identity = withContext(Dispatchers.IO) { container.signIn(raw) }
                AppLog.i("account", "cookie imported uid=${identity.take(8)}")
                invalidatePlaybackResolution("cookie import")
                _state.update {
                    it.copy(
                        signedIn = true,
                        account = identity,
                        accounts = container.accounts(),
                        autoClaim = container.autoClaim(),
                        message = "已导入账号",
                    )
                }
                retryPendingAuthPlayback()
                refreshListening()
                scheduleHistoryFlush(identity)
                loadHome()
            } catch (error: Exception) {
                AppLog.w("account", "cookie import failed: ${describe(error)}")
                _state.update { it.copy(message = describe(error)) }
            }
        }
    }

    fun signOut() {
        val identity = _state.value.account
        container.signOut(identity)
        pendingAuthTrackId = null
        pendingAuthPositionMs = 0L
        AppLog.i("account", "signed out uid=${identity?.take(8) ?: "-"}")
        invalidatePlaybackResolution("sign out")
        _state.update {
            it.copy(
                signedIn = false,
                account = null,
                accounts = container.accounts(),
                subscriptions = emptyList(),
                updates = emptyList(),
                history = emptyList(),
                favorites = emptyList(),
                message = "已退出账号",
            )
        }
    }

    /** Pulls nickname/avatar for every stored account; silent unless manual. */
    fun syncProfiles(manual: Boolean = false) {
        viewModelScope.launch {
            // New episodes of albums the user switched on are picked up while
            // the app is alive; the scan is cheap when nothing is enabled.
            launch(Dispatchers.IO) { runCatching { container.autoDownloads.scanAll() } }
            val accounts = container.accounts()
            var failure: String? = null
            for (account in accounts) {
                runCatching { withContext(Dispatchers.IO) { container.refreshProfile(account.identity) } }
                    .onFailure { failure = it.message }
            }
            val refreshed = container.accounts()
            val named = refreshed.any { it.nickname.isNotEmpty() }
            _state.update {
                it.copy(
                    accounts = refreshed,
                    message = when {
                        !manual -> it.message
                        named -> "已同步账号资料"
                        else -> failure ?: "该账号没有可同步的公开资料"
                    },
                )
            }
        }
    }

    fun renameAccount(identity: String, nickname: String) {
        runCatching { container.renameAccount(identity, nickname) }
            .onSuccess { _state.update { it.copy(accounts = container.accounts(), message = "已更新账号名") } }
            .onFailure { error -> _state.update { it.copy(message = describe(error)) } }
    }

    fun refreshAccounts() {
        val list = container.accounts()
        _state.update {
            it.copy(
                accounts = list,
                autoClaim = container.autoClaim(),
                signedIn = list.isNotEmpty(),
                account = container.activeAccount ?: list.firstOrNull()?.identity,
            )
        }
    }

    fun setPrimaryAccount(identity: String) = accountAction(
        { container.setPrimaryAccount(identity) },
        "已设为主账号",
    ) {
        AppLog.i("account", "primary account set acct=${identity.take(8)}")
        invalidatePlaybackResolution("set primary account")
        retryPendingAuthPlayback()
    }

    /**
     * Switches the account in use and reloads everything that belongs to it.
     *
     * The previous account's lists are cleared first, otherwise its subscriptions
     * and favourites stay on screen until each request happens to come back.
     */
    fun switchAccount(identity: String) {
        if (identity == _state.value.account) return
        viewModelScope.launch {
            _state.update { it.copy(accountBusy = true) }
            try {
                withContext(Dispatchers.IO) { container.switchAccount(identity) }
                AppLog.i("account", "switched account acct=${identity.take(8)}")
                invalidatePlaybackResolution("switch account")
                _state.update {
                    it.copy(
                        signedIn = true,
                        account = identity,
                        accounts = container.accounts(),
                        subscriptions = emptyList(),
                        moreSubscriptions = false,
                        subscriptionPage = 0,
                        updates = emptyList(),
                        moreUpdates = false,
                        nextTimeline = null,
                        history = emptyList(),
                        favorites = emptyList(),
                        moreFavorites = false,
                        favoritePage = 0,
                        favoriteIds = emptySet(),
                        bookmarks = container.bookmarks(),
                        message = "已切换账号",
                    )
                }
                refreshListening()
                scheduleHistoryFlush(identity)
                retryPendingAuthPlayback()
                loadHome()
            } catch (error: Exception) {
                AppLog.w("account", "switch account failed: ${describe(error)}")
                _state.update { it.copy(message = describe(error)) }
            } finally {
                _state.update { it.copy(accountBusy = false) }
            }
        }
    }

    fun removeAccount(identity: String) = accountAction({ container.removeAccount(identity) }, "已移除账号") {
        pendingAuthTrackId = null
        pendingAuthPositionMs = 0L
        invalidatePlaybackResolution("remove account")
        _state.update {
            it.copy(signedIn = container.isSignedIn(container.activeAccount), account = container.activeAccount)
        }
    }

    fun queryQuota(identity: String) = accountAction({
        container.refreshQuota(identity)
    }, "听时已更新")

    fun claimOnce(identity: String) = accountAction({
        container.claimOnce(identity)
    }, "已发送领取请求")

    fun resumeRewards(identity: String) = accountAction({
        container.resumeRewards(identity)
    }, "已恢复自动领取")

    fun setAutoClaim(enabled: Boolean) = accountAction({
        container.setAutoClaim(enabled)
    }, if (enabled) "已开启自动领取" else "已关闭自动领取")

    private fun accountAction(block: () -> Unit, success: String, after: () -> Unit = {}) {
        viewModelScope.launch {
            _state.update { it.copy(accountBusy = true) }
            try {
                withContext(Dispatchers.IO) { block() }
                after()
                _state.update {
                    it.copy(accounts = container.accounts(), autoClaim = container.autoClaim(), message = success)
                }
            } catch (error: Exception) {
                _state.update { it.copy(message = describe(error), accounts = container.accounts()) }
            } finally {
                _state.update { it.copy(accountBusy = false) }
            }
        }
    }

    // ------------------------------------------------------------- sms sign-in

    fun geetestConfig(): Map<String, Any> = login.config()

    /** Sends one SMS off the main thread; [onResult] gets the challenge or an error. */
    fun sendSms(
        mobile: String,
        geetest: Map<String, String>,
        onResult: (challenge: String?, error: String?) -> Unit,
    ) {
        viewModelScope.launch {
            try {
                val challenge = withContext(Dispatchers.IO) { login.sendSms(mobile, geetest) }
                onResult(challenge, null)
            } catch (error: Exception) {
                onResult(null, describe(error))
            }
        }
    }

    /** Verifies the code and commits the account; the dialog shows the result. */
    fun verifySms(
        challengeId: String,
        code: String,
        makePrimary: Boolean,
        onResult: (error: String?) -> Unit,
    ) {
        viewModelScope.launch {
            try {
                val result = withContext(Dispatchers.IO) { login.verifySms(challengeId, code) }
                val identity = withContext(Dispatchers.IO) { container.signIn(result, makePrimary) }
                AppLog.i("account", "sms login ok acct=${identity.take(8)}")
                invalidatePlaybackResolution("sms login")
                val credentials = result.credentials
                _state.update {
                    it.copy(
                        signedIn = true,
                        account = identity,
                        accounts = container.accounts(),
                        autoClaim = container.autoClaim(),
                        message = "已登录 " + result.nickname.ifEmpty { "账号 ${credentials.uid}" },
                    )
                }
                retryPendingAuthPlayback()
                refreshListening()
                scheduleHistoryFlush(identity)
                loadHome()
                syncProfiles()
                onResult(null)
            } catch (error: Exception) {
                AppLog.w("account", "sms login failed: ${describe(error)}")
                onResult(describe(error))
            }
        }
    }

    fun cancelSmsLogin() = login.clear()

    // ---------------------------------------------------------------- settings

    fun themeMode(): String = container.themeMode()

    fun setThemeMode(mode: String) = container.setThemeMode(mode)

    fun oledBlack(): Boolean = container.oledBlack()

    fun setOledBlack(enabled: Boolean) = container.setOledBlack(enabled)

    fun dismissMessage() = _state.update { it.copy(message = null) }

    /** Background claim pass; runs on start and then every few minutes. */
    private suspend fun autoClaimLoop() {
        while (true) {
            if (container.autoClaim()) {
                val identity = container.activeAccount
                if (identity != null) {
                    runCatching { withContext(Dispatchers.IO) { container.refreshRewards(identity) } }
                    _state.update { it.copy(accounts = container.accounts()) }
                }
            }
            delay(5 * 60 * 1000L)
        }
    }

    companion object {
        /** Upper bound on catalogue pages a single queue extension may read. */
        private const val MAX_ALBUM_PAGES = 60
        /** Counts are one request per album, so a shelf refresh fills a page at most. */
        private const val MAX_SUBSCRIPTION_TOTALS = 30
        /** Covers an expired URL plus a couple of dropped sockets. */
        private const val MAX_PLAYBACK_RECOVERIES = 3
        private const val RECOVERY_DELAY_MS = 2_000L
        /** Extra attempts when the next episode cannot be resolved at a track end. */
        private const val MAX_AUTO_ADVANCE_RETRIES = 3
        private const val AUTO_ADVANCE_RETRY_MS = 3_000L

        /** Pages fetched per round when growing the queue. */
        private const val QUEUE_PAGE_FETCH = 2
        /** Pause between background queue batches so UI requests keep a slot. */
        private const val QUEUE_BATCH_GAP_MS = 300L

        /** Errors that mean the listening meter cannot start or continue. */
        val BILLING_REFUSALS = setOf("insufficient_quota", "usage_uncertain", "rejected", "invalid_speed")

        /** Refusals that mean the session really cannot continue; only these stop playback. */
        val HARD_BILLING_STOPS = setOf("insufficient_quota", "rejected")

        /** Errors a fresh login can resolve; the failed episode is retried after sign-in. */
        val AUTH_ERRORS = setOf("login_required", "login_expired", "auth_required")

        /** History uploads back off from 10 s up to five minutes. */
        private const val FIRST_HISTORY_RETRY_MS = 10_000L
        private const val MAX_HISTORY_RETRY_MS = 300_000L
        private const val MAX_HISTORY_ATTEMPTS = 8
    }

    override fun onCleared() {
        ticker?.cancel()
        // Leaving the process saves the last seconds; an unknown debit journal
        // is never replayed, so a crash cannot double-charge.
        runCatching { container.ledger.captureForRestore() }
        login.clear()
        super.onCleared()
    }

    private fun describe(error: Throwable): String =
        if (error is XmlyException) error.message else (error.message ?: "操作失败")
}
