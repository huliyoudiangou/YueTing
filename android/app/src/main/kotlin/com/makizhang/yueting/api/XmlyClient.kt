package com.makizhang.yueting.api

import java.time.Instant
import org.json.JSONArray
import org.json.JSONObject
import com.makizhang.yueting.data.AppLog
import com.makizhang.yueting.data.QuotaSource
import com.makizhang.yueting.model.Album
import com.makizhang.yueting.model.AlbumPage
import com.makizhang.yueting.model.Comment
import com.makizhang.yueting.model.CommentPage
import com.makizhang.yueting.model.ResolvedAudio
import com.makizhang.yueting.model.Credentials
import com.makizhang.yueting.model.Quota
import com.makizhang.yueting.model.SearchPage
import com.makizhang.yueting.model.Track
import com.makizhang.yueting.model.XMLY_ALBUM_PAGE_SIZE
import com.makizhang.yueting.model.XmlyException
import com.makizhang.yueting.model.coverUrl
import com.makizhang.yueting.model.mediaUri
import com.makizhang.yueting.model.publicRaw
import com.makizhang.yueting.model.xmlyIdentifier
import com.makizhang.yueting.model.xmlyPositive

/**
 * Read-only Ximalaya API surface for one account (or anonymous use).
 *
 * Billing calls live here too because the signature scheme is account scoped;
 * [UsageLedger] decides when they run.
 */
class XmlyClient(
    private val http: XmlyHttp = XmlyHttp(),
    val credentials: Credentials? = null,
    private val clock: () -> Instant = { Instant.ofEpochMilli(ServerClock.now()) },
    /** Mobile base URL; overridable so tests can point it at a local server. */
    internal val mobile: String = MOBILE,
    private val searchOrigin: String = XmlyHttp.SEARCH_ORIGIN,
    /** History collector base URL; also overridable for tests. */
    internal val collector: String = COLLECTOR,
) : QuotaSource {
    val identity: String = credentials?.identity ?: ANONYMOUS
    private val albums = LinkedHashMap<String, Album>()
    private val albumDetailLocks = Any()
    private val defaultDescFlags = HashMap<String, Boolean>()
    private val metadata = object : LinkedHashMap<String, Track>() {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Track>?): Boolean = size > 512
    }

    /** Unauthenticated mobile GET used by the public index endpoints. */
    fun getMobile(path: String, query: Map<String, String> = emptyMap()): JSONObject =
        http.get(mobile, path, query = query)

    fun accountAvailable(): Boolean = credentials != null

    /**
     * Lite-client request bound to this client's account (or anonymous).
     *
     * Writes are never retried by [XmlyHttp], so an unknown outcome surfaces as
     * `uncertain` instead of being replayed.
     */
    fun request(
        method: String,
        origin: String,
        path: String,
        query: Map<String, String> = emptyMap(),
        form: Map<String, String>? = null,
        json: Map<String, Any?>? = null,
        account: Boolean = true,
        readOnly: Boolean = true,
        signed: Boolean = false,
        headers: Map<String, String> = emptyMap(),
    ): JSONObject {
        val bound = if (account) credentials else null
        if (account && bound == null) {
            throw XmlyException("login_required", "请先登录", definitive = true)
        }
        val merged = LinkedHashMap<String, String>()
        merged.putAll(originHeaders(origin))
        merged.putAll(headers)
        val limit = if (origin == COLLECTOR) 8 * 1024 * 1024 else XmlyHttp.MAX_RESPONSE_BYTES
        return when {
            method == "GET" -> http.get(
                origin = origin,
                path = path,
                query = query,
                credentials = bound,
                signed = signed,
                readOnly = readOnly,
                headers = merged,
                responseLimit = limit,
            )

            form != null -> http.postForm(
                origin = origin,
                path = path,
                query = query,
                form = form,
                credentials = bound,
                readOnly = readOnly,
                headers = merged,
            )

            else -> http.postJson(
                origin = origin,
                path = path,
                query = query,
                json = json ?: emptyMap(),
                credentials = bound,
                readOnly = readOnly,
                headers = merged,
            )
        }
    }

    /**
     * Fetches Ximalaya's official recommended (and user-saved) intro/outro skip
     * positions for an album via `mobile-settings/v1/skipsegment/get/{ts}`.
     *
     * Requires a main-app device cookie (falls back to an anonymous device cookie
     * when signed out, since the endpoint returns HTTP 500 without `1&_device`).
     */
    fun skipSegment(albumId: String): AlbumSkipSegment? {
        val id = xmlyIdentifier(albumId)
        val cookie = mainAppCookie() ?: ANONYMOUS_MAIN_APP_COOKIE
        val payload = http.get(
            mobile,
            "/mobile-settings/v1/skipsegment/get/${ServerClock.now()}",
            query = mapOf("albumId" to id, "isShowRecommend" to "true"),
            headers = mapOf(
                "User-Agent" to MAIN_APP_UA,
                "Cookie" to cookie,
            ),
        )
        val data = payload.optJSONObject("data") ?: return null
        val headMs = data.optInt("headSkip", 0).coerceAtLeast(0)
        val tailMs = data.optInt("tailSkip", 0).coerceAtLeast(0)
        val rec = data.optJSONObject("recommendSkip")
        val hasRecommend = rec?.optBoolean("recommend", false) == true
        val recHeadMs = rec?.optInt("recommendHeadSkip", 0)?.coerceAtLeast(0) ?: 0
        val recTailMs = rec?.optInt("recommendHeadTail", 0)?.coerceAtLeast(0) ?: 0
        return AlbumSkipSegment(
            albumId = id,
            headMs = headMs,
            tailMs = tailMs,
            recommendHeadMs = recHeadMs,
            recommendTailMs = recTailMs,
            hasRecommend = hasRecommend,
        )
    }

    /**
     * Cookie shaped for the main-app user endpoints. The lite cookie is
     * answered with an empty 404 by the mobile-user routes.
     */
    fun mainAppCookie(): String? {
        val account = credentials ?: return null
        return "1&_token=${account.token}; 1&_device=android&${account.deviceId}&9.5.1; " +
            "channel=and-d10; impl=com.ximalaya.ting.android; appid=1463"
    }

    /** Account identity fields required by the history signature. */
    fun context(): Map<String, String> {
        val account = credentials ?: throw XmlyException("login_required", "历史同步需要登录", definitive = true)
        return mapOf(
            "uid" to account.uid,
            "token" to account.token.substringAfter('&'),
            "device" to "android",
            "deviceId" to account.deviceId,
            "version" to "3.4.10",
            "channel" to "and-f5",
            "impl" to "com.ximalaya.ting.lite",
        )
    }

    // ---------------------------------------------------------------- catalogue

    fun search(query: String, kind: String = "track", page: Int = 1, pageSize: Int = 20): SearchPage {
        if (query.isBlank() || query.length > 200 || kind !in setOf("track", "album")) {
            throw XmlyException("invalid_search", "请输入 1..200 字的关键词", definitive = true)
        }
        paging(page, pageSize)
        val payload = http.get(
            searchOrigin,
            "/revision/search",
            query = mapOf(
                "kw" to query.trim(),
                "core" to kind,
                "page" to page.toString(),
                "rows" to pageSize.toString(),
                "device" to "iPhone",
                "condition" to "relation",
                "spellchecker" to "true",
            ),
        )
        val values = payload.optJSONObject("data")
            ?.optJSONObject("result")
            ?.optJSONObject("response")
            ?: throw XmlyException("invalid_catalogue", "搜索结果无效")
        val docs = values.optJSONArray("docs") ?: throw XmlyException("invalid_catalogue", "搜索结果无效")
        val tracks = mutableListOf<Track>()
        val found = mutableListOf<Album>()
        for (index in 0 until minOf(docs.length(), pageSize)) {
            val raw = docs.optJSONObject(index) ?: continue
            val map = raw.toPlainMap()
            if (kind == "album") {
                val id = map["albumId"] ?: map["id"] ?: continue
                found += albumFromApi(map, xmlyIdentifier(id.toString()))
            } else {
                val track = trackFromApi(map)
                if (track != null) tracks += track
            }
        }
        val total = values.optInt("numFound", docs.length())
        return SearchPage(tracks, found, page, pageSize, total, kind)
    }

    /**
     * Loads the album page that contains [trackId], or null when it is not found
     * within [maxPages].
     *
     * The catalogue endpoint ignores a `trackId` filter, so the only reliable way
     * to find where an episode lives is to walk the pages. The first page is
     * checked alone because most taps land there; searching further is bounded so
     * a bogus id cannot walk a 3000-episode album.
     */
    /**
     * Finds the album page that holds [trackId].
     *
     * [hintOrdinal] is the episode number the caller already knows (a history
     * row shows it in the title); it turns the common case into one request
     * instead of walking the catalogue. The remaining pages are fetched a few
     * at a time, because a 2000-episode album used to cost twelve sequential
     * round trips before anything played.
     */
    fun albumPageWith(
        albumId: String,
        trackId: String,
        hintOrdinal: Int? = null,
        maxPages: Int = 60,
    ): AlbumPage? {
        val wanted = "xmly:${trackId.substringAfter(':')}"
        fun holds(data: AlbumPage): Boolean = data.tracks.any { it.id == wanted }

        if (hintOrdinal != null && hintOrdinal > 0) {
            val candidate = (hintOrdinal - 1) / XMLY_ALBUM_PAGE_SIZE + 1
            if (candidate <= maxPages) {
                runCatching { album(albumId, page = candidate) }.getOrNull()
                    ?.takeIf(::holds)
                    ?.let { return it }
            }
        }
        val first = album(albumId, page = 1)
        if (holds(first)) return first
        val pages = ((first.total + first.pageSize - 1) / first.pageSize).coerceAtMost(maxPages)
        var page = 2
        while (page <= pages) {
            val batch = (page until minOf(page + PARALLEL_PAGE_FETCH, pages + 1)).toList()
            val results = batch.map { index ->
                index to runCatching { album(albumId, page = index) }.getOrNull()
            }
            results.firstOrNull { (_, data) -> data != null && holds(data) }
                ?.let { return it.second }
            page += batch.size
        }
        return null
    }

    fun album(albumId: String, page: Int = 1, pageSize: Int = XMLY_ALBUM_PAGE_SIZE, ascending: Boolean = true): AlbumPage {
        val number = xmlyIdentifier(albumId)
        paging(page, pageSize, XMLY_ALBUM_PAGE_SIZE)
        val defaultDesc = albumDefaultDescending(number)
        val payload = http.get(
            mobile,
            "/mobile/v1/album/track/v2",
            query = mapOf(
                "albumId" to number,
                "pageId" to page.toString(),
                "pageSize" to pageSize.toString(),
                // The official isAsc toggle flips the album's default order, not absolute ASC.
                "isAsc" to (ascending != defaultDesc).toString(),
                "device" to "android",
                "isQueryInvitationBrand" to "true",
            ),
        )
        val data = payload.optJSONObject("data")
            ?: throw XmlyException("invalid_catalogue", "专辑列表无效")
        val total = total(data.opt("totalCount"), "专辑分页总数无效")
        val list = data.optJSONArray("list") ?: throw XmlyException("invalid_catalogue", "专辑列表无效")
        if (data.has("pageId") && total(data.opt("pageId"), "专辑分页无效") != page) {
            throw XmlyException("invalid_catalogue", "专辑分页无效")
        }
        if (data.has("pageSize") && total(data.opt("pageSize"), "专辑分页无效") != pageSize) {
            throw XmlyException("invalid_catalogue", "专辑分页无效")
        }
        val expected = (total - (page - 1) * pageSize).coerceIn(0, pageSize)
        // A stale totalCount makes the last page shorter than arithmetic says,
        // so only an oversized or entirely empty page is treated as broken.
        if (list.length() > pageSize || (list.length() == 0 && expected > 0)) {
            throw XmlyException("incomplete_catalogue", "专辑分页不完整，请刷新重试")
        }
        payload.optJSONObject("album")?.opt("albumId")?.let {
            if (xmlyIdentifier(it.toString()) != number) {
                throw XmlyException("id_mismatch", "专辑信息不匹配")
            }
        }
        data.opt("albumId")?.let {
            if (xmlyIdentifier(it.toString()) != number) throw XmlyException("id_mismatch", "专辑信息不匹配")
        }
        val seen = mutableSetOf<String>()
        val tracks = mutableListOf<Track>()
        for (index in 0 until list.length()) {
            val raw = list.optJSONObject(index) as? JSONObject
                ?: throw XmlyException("invalid_catalogue", "专辑声音信息无效")
            val map = raw.toPlainMap()
            for (key in listOf("albumId", "album_id")) {
                val value = map[key] ?: continue
                if (xmlyIdentifier(value.toString()) != number) {
                    throw XmlyException("id_mismatch", "专辑包含其他专辑的声音")
                }
            }
            val id = xmlyIdentifier((map["trackId"] ?: map["id"] ?: "").toString())
            if (!seen.add(id)) throw XmlyException("duplicate_page", "专辑声音重复，请刷新重试")
            // The ordinal is display metadata only; the service order rules.
            albumOrder(map)
            val position = (page - 1) * pageSize + index + 1
            val official = if (ascending) position else if (total > 0) total - position + 1 else null
            trackFromApi(map, albumId = number, officialPosition = official)?.let(tracks::add)
        }
        // Some responses omit the album object; fall back to the track rows so
        // the header never renders an empty title. Reuse cached album metadata
        // across pages so paging 20 pages does not fire 20 extra detail calls.
        val albumMap = payload.optJSONObject("album")?.toPlainMap()
            ?: data.toPlainMap()
        val cached = synchronized(albums) { albums[number] }
        val hasInlineTitle = (albumMap["albumTitle"] ?: albumMap["title"])?.toString()?.isNotBlank() == true
        val detail: Map<String, Any?> = when {
            cached != null && cached.title.isNotEmpty() -> {
                // Keep cached title/artist/intro, overlay fresh total from this page.
                emptyMap()
            }
            hasInlineTitle -> emptyMap()
            else -> {
                // Double-check under lock so concurrent page fetches don't each call detail.
                synchronized(albumDetailLocks) {
                    val again = synchronized(albums) { albums[number] }
                    if (again != null && again.title.isNotEmpty()) emptyMap()
                    else albumDetail(number)
                }
            }
        }
        val baseMap = if (cached != null && cached.title.isNotEmpty()) {
            albumMap + cached.raw
        } else {
            albumMap
        }
        val album = albumFromApi(baseMap + detail, number, total).let { parsed ->
            if (parsed.title.isNotEmpty()) {
                parsed
            } else {
                val fromTrack = tracks.firstOrNull { it.album.isNotEmpty() }?.album ?: ""
                if (fromTrack.isEmpty()) {
                    parsed
                } else {
                    Album(
                        rawId = parsed.id,
                        title = fromTrack,
                        artist = parsed.artist,
                        intro = parsed.intro,
                        coverUrl = parsed.coverUrl,
                        total = parsed.total,
                        raw = parsed.raw,
                    )
                }
            }
        }
        synchronized(albums) {
            albums[number] = album
            while (albums.size > 512) albums.remove(albums.keys.first())
        }
        synchronized(metadata) {
            for (track in tracks) metadata[track.number] = track
        }
        return AlbumPage(album, tracks, page, pageSize, total)
    }

    /**
     * Episode count for [albumId].
     *
     * The subscription feed returns no count at all, so the shelf asks this
     * once per album. The track page knows the number while the detail
     * endpoint does not consistently carry it, so one episode is requested
     * and its `totalCount` is read.
     */
    fun albumTrackCount(albumId: String): Int {
        val id = xmlyIdentifier(albumId)
        if (id.isEmpty()) return 0
        val payload = runCatching {
            http.get(
                mobile,
                "/mobile/v1/album/track/v2",
                query = mapOf(
                    "albumId" to id,
                    "pageId" to "1",
                    "pageSize" to "1",
                    "isAsc" to "true",
                    "device" to "android",
                ),
            )
        }.getOrNull() ?: return 0
        val data = payload.optJSONObject("data") ?: return 0
        val raw = data.opt("totalCount") ?: return 0
        return when (raw) {
            is Number -> raw.toInt()
            is String -> raw.trim().toIntOrNull() ?: 0
            else -> 0
        }
    }

    /**
     * Album header metadata; the track page alone returns no album object, so
     * the title, anchor and intro come from the detail endpoint.
     */
    /** Whether the album's default order in Ximalaya is newest-first (isRecordDesc). Cached per client. */
    private fun albumDefaultDescending(number: String): Boolean {
        synchronized(defaultDescFlags) {
            defaultDescFlags[number]?.let { return it }
        }
        val cachedRaw = synchronized(albums) { albums[number] }?.raw?.get("isRecordDesc")
        parseBoolFlag(cachedRaw)?.let { flag ->
            synchronized(defaultDescFlags) { defaultDescFlags[number] = flag }
            return flag
        }
        val payload = runCatching {
            http.get(
                mobile,
                "/mobile/v1/album/info",
                query = mapOf("albumId" to number, "device" to "android"),
            )
        }.getOrNull()
        val flag = if (payload != null) {
            parseBoolFlag(payload.opt("isRecordDesc"))
                ?: parseBoolFlag(payload.optJSONObject("data")?.opt("isRecordDesc"))
                ?: false
        } else {
            false
        }
        synchronized(defaultDescFlags) { defaultDescFlags[number] = flag }
        return flag
    }

    private fun parseBoolFlag(v: Any?): Boolean? = when (v) {
        null, JSONObject.NULL -> null
        is Boolean -> v
        is Number -> v.toInt() != 0
        is String -> when (v.trim().lowercase()) {
            "true", "1" -> true
            "false", "0" -> false
            else -> null
        }
        else -> null
    }

    private fun albumDetail(album: String): Map<String, Any?> {
        val payload = runCatching {
            http.get(
                mobile,
                "/mobile-album/album/detail",
                query = mapOf("albumId" to album, "device" to "android"),
            )
        }.getOrNull() ?: return emptyMap()
        val data = payload.optJSONObject("data") ?: return emptyMap()
        val info = data.optJSONObject("album") ?: return emptyMap()
        val plain = info.toPlainMap().toMutableMap()
        data.optJSONObject("user")?.let { user ->
            (user.opt("nickname") as? String)?.let { plain["nickname"] = it }
            (user.opt("avatar") as? String)?.let { plain["avatar"] = it }
        }
        data.optJSONObject("detail")?.let { detail ->
            (detail.opt("intro") as? String)?.takeIf { it.isNotEmpty() }?.let { plain["intro"] = it }
        }
        // `title` is the detail endpoint's name for the album title.
        (plain["title"] as? String)?.let { if (it.isNotEmpty()) plain["albumTitle"] = it }
        return plain
    }

    // -------------------------------------------------------------------- track

    fun track(number: String): Track {
        val id = xmlyIdentifier(number)
        val map = trackInfoMap(id)
        return trackFromApi(map) ?: throw XmlyException("missing_track", "声音信息缺失")
    }

    /**
     * One page of comments for [number].
     *
     * Served by the web comment service, which answers anonymously, so the tab
     * works while signed out. Its envelope uses `ret == 200` rather than `0`; the
     * search origin already expects that code, which is why the request is bound
     * to it instead of the mobile host.
     */
    fun trackComments(number: String, page: Int = 1, pageSize: Int = 20): CommentPage {
        val id = xmlyIdentifier(number)
        if (id.isEmpty()) throw XmlyException("invalid_track", "声音编号无效", definitive = true)
        val size = pageSize.coerceIn(1, MAX_COMMENT_PAGE_SIZE)
        paging(page, size, MAX_COMMENT_PAGE_SIZE)
        // Prefer Ximalaya's official mobile comment endpoint (works reliably even when web is throttled).
        val mobilePage = runCatching {
            val cookie = mainAppCookie() ?: ANONYMOUS_MAIN_APP_COOKIE
            val payload = http.get(
                mobile,
                "/comment-mobile/v1/track/comment",
                query = mapOf(
                    "trackId" to id,
                    "pageId" to page.toString(),
                    "pageSize" to size.toString(),
                ),
                headers = mapOf(
                    "User-Agent" to MAIN_APP_UA,
                    "Cookie" to cookie,
                ),
            )
            val commentNode = payload.optJSONObject("comment") ?: org.json.JSONObject()
            val list = commentNode.optJSONArray("list") ?: org.json.JSONArray()
            val comments = ArrayList<Comment>(list.length())
            for (index in 0 until list.length()) {
                commentFromApi(list.optJSONObject(index))?.let { comments.add(it) }
            }
            CommentPage(
                comments = comments,
                page = commentNode.optInt("pageId", page).coerceAtLeast(1),
                totalPages = commentNode.optInt("maxPageId", 0),
                total = commentNode.optInt("totalCount", comments.size),
            )
        }.getOrNull()
        if (mobilePage != null && (mobilePage.comments.isNotEmpty() || mobilePage.total > 0)) {
            return mobilePage
        }
        val payload = request(
            method = "GET",
            origin = searchOrigin,
            path = "/revision/comment/queryComments",
            query = mapOf("trackId" to id, "page" to page.toString(), "pageSize" to size.toString()),
            account = false,
            readOnly = true,
        )
        val data = payload.optJSONObject("data") ?: org.json.JSONObject()
        val list = data.optJSONArray("comments") ?: org.json.JSONArray()
        val comments = ArrayList<Comment>(list.length())
        for (index in 0 until list.length()) {
            commentFromApi(list.optJSONObject(index))?.let { comments.add(it) }
        }
        return CommentPage(
            comments = comments,
            page = data.optInt("currentPage", page),
            totalPages = data.optInt("totalPage", 0),
            total = data.optInt("totalComment", comments.size),
        )
    }

    /**
     * One page of album-level ("全书") comments for [albumId].
     *
     * Served anonymously by Ximalaya's mobile album comment service; [hot]
     * selects score-ranked comments (`content-score-desc`) vs newest first
     * (`time-desc`).
     */
    fun albumComments(
        albumId: String,
        page: Int = 1,
        pageSize: Int = 20,
        hot: Boolean = true,
    ): CommentPage {
        val id = xmlyIdentifier(albumId)
        val size = pageSize.coerceIn(1, MAX_COMMENT_PAGE_SIZE)
        val ts = System.currentTimeMillis()
        val payload = http.get(
            mobile,
            "/album-comment-mobile/web/album/comment/list/query/$ts",
            query = mapOf(
                "albumId" to id,
                "order" to if (hot) "content-score-desc" else "time-desc",
                "pageId" to page.coerceAtLeast(1).toString(),
                "pageSize" to size.toString(),
                "v" to "1",
            ),
            headers = mapOf(
                "User-Agent" to MAIN_APP_UA,
                "Referer" to "$WEB/album/$id",
            ),
        )
        val data = payload.optJSONObject("data") ?: org.json.JSONObject()
        val commentNode = data.optJSONObject("comments") ?: org.json.JSONObject()
        val list = commentNode.optJSONArray("list") ?: org.json.JSONArray()
        val comments = ArrayList<Comment>(list.length())
        for (index in 0 until list.length()) {
            commentFromApi(list.optJSONObject(index))?.let { comments.add(it) }
        }
        val total = commentNode.optInt("totalCount", 0)
            .takeIf { it > 0 }
            ?: data.optInt("allCommentsCount", comments.size)
        return CommentPage(
            comments = comments,
            page = commentNode.optInt("pageId", page).coerceAtLeast(1),
            totalPages = commentNode.optInt("maxPageId", 0),
            total = total,
        )
    }

    /**
     * Resolves the best playable URL for [number].
     *
     * Paid tracks are only resolved for a logged-in account with listening time
     * available; the caller must treat `requiresReward` as a billing obligation.
     */
    fun resolve(number: String, quality: String = "auto"): ResolvedAudio {
        val startedAt = System.currentTimeMillis()
        val trackLabel = runCatching { xmlyIdentifier(number) }.getOrDefault(number)
        return try {
            val audio = resolveInternal(number, quality)
            val host = runCatching { java.net.URI(audio.url).host }.getOrNull() ?: "?"
            AppLog.i(
                "resolve",
                "track=$trackLabel acct=${accountTag()} quality=${audio.actualQuality} " +
                    "reward=${audio.requiresReward} host=$host ${System.currentTimeMillis() - startedAt}ms",
            )
            audio
        } catch (error: XmlyException) {
            AppLog.w(
                "resolve",
                "track=$trackLabel acct=${accountTag()} quality=$quality failed " +
                    "code=${error.code} ${error.message} ${System.currentTimeMillis() - startedAt}ms",
            )
            throw error
        }
    }

    private fun accountTag(): String = credentials?.let { "uid=${it.uid}" } ?: "anonymous"

    private fun resolveInternal(number: String, quality: String): ResolvedAudio {
        val requested = if (quality == "auto") "auto" else quality.lowercase()
        if (requested != "auto" && requested !in QUALITIES) {
            throw XmlyException("invalid_quality", "音质设置无效", definitive = true)
        }
        val id = xmlyIdentifier(number)
        var info = trackInfoMap(id)
        AppLog.d(
            "resolve",
            "baseInfo track=$id acct=${accountTag()} isPaid=${info["isPaid"]} " +
                "isAuthorized=${info["isAuthorized"]} isPreview=${info["isPreview"]}",
        )
        var requiresReward = false
        if (info["isPaid"] != false && info["isAuthorized"] != true) {
            val account = credentials
                ?: throw XmlyException("login_required", "请先导入极速版登录信息", definitive = true)
            val current = activity("config", null)
            AppLog.d(
                "resolve",
                "quota track=$id acct=${accountTag()} newDevice=${current.newDevice} " +
                    "remaining=${current.remainingSeconds}",
            )
            if (!current.newDevice && current.remainingSeconds <= 0) {
                throw XmlyException("insufficient_quota", "听时不足，请前往官方 App 获取听时", definitive = true)
            }
            requiresReward = true
            info = trackInfoMap(id, current)
            if (info["isPaid"] == false || info["isAuthorized"] == true) requiresReward = false
            AppLog.d(
                "resolve",
                "authorizedInfo track=$id isPaid=${info["isPaid"]} isAuthorized=${info["isAuthorized"]} " +
                    "requiresReward=$requiresReward",
            )
            if (account.uid.isEmpty()) throw XmlyException("login_required", "请先登录", definitive = true)
        }
        if (info["isPreview"] == true || info["isTrial"] == true) {
            throw XmlyException("preview_only", "仅获得试听音频，不能下载完整声音", definitive = true)
        }
        val candidates = LinkedHashMap<String, String>()
        fun add(type: String, value: Any?, encrypted: Boolean) {
            val text = value as? String ?: return
            if (text.isEmpty() || candidates.containsKey(type)) return
            val decoded = if (encrypted && !text.startsWith("http://") && !text.startsWith("https://")) {
                XmlyCrypto.decrypt(text, XmlyCrypto.playKey)
            } else {
                text
            }
            candidates[type] = mediaUri(decoded)
        }
        val accountPresent = credentials != null
        val listOnly = accountPresent
        if (!listOnly || candidates.isEmpty()) {
            add("mp3_64", info["playUrl64"], encrypted = true)
            add("mp3_32", info["playUrl32"], encrypted = true)
        }
        if (accountPresent) {
            val rawList = info["playUrlList"]
            val list = when (rawList) {
                null -> null
                is String -> runCatching { JSONArray(rawList) }.getOrElse {
                    throw XmlyException("invalid_media", "音频列表格式无效")
                }
                is JSONArray -> rawList
                is List<*> -> JSONArray(rawList.toString())
                else -> throw XmlyException("invalid_media", "音频列表格式无效")
            }
            if (list != null) {
                for (index in 0 until list.length()) {
                    val item = list.optJSONObject(index) ?: continue
                    val type = item.optString("type").lowercase()
                    if (type !in QUALITIES) continue
                    add(type, item.opt("url"), encrypted = true)
                }
            }
        }
        if (candidates.isEmpty() && accountPresent && info["isPaid"] != false) {
            // Paid authorization is the only place a full paid URL comes from:
            // the lite client never exposes it on baseInfo for chargeable items.
            val trackForPaid = trackFromApi(info) ?: throw XmlyException("missing_track", "声音信息缺失")
            AppLog.d("resolve", "paid endpoint track=$id acct=${accountTag()}")
            val paid = paidAudio(
                metadata = http.get(
                    origin = PAID,
                    path = "/mobile/track/pay/$id/ts-${clock().toEpochMilli()}",
                    query = mapOf("device" to "android"),
                    credentials = credentials,
                    readOnly = true,
                ),
                trackId = id,
                albumId = trackForPaid.albumKey,
            )
            candidates[paid.actualQuality] = paid.url
        }
        if (candidates.isEmpty()) {
            throw XmlyException(
                "permission_denied",
                "当前没有获得完整音频地址，请检查听时与版权权限",
                definitive = true,
            )
        }
        val chosen = if (requested != "auto" && candidates.containsKey(requested)) {
            requested
        } else {
            QUALITIES.first { candidates.containsKey(it) }
        }
        val track = trackFromApi(info) ?: throw XmlyException("missing_track", "声音信息缺失")
        var url = candidates.getValue(chosen)
        // API-host URLs are redirects to the CDN; resolve them here so the
        // player only ever sees a final https object URL.
        if (!url.contains(".xmcdn.com/")) {
            url = mediaUri(http.followRedirect(url))
        }
        return ResolvedAudio(
            url = url,
            requiresReward = requiresReward,
            track = track,
            actualQuality = chosen,
            accountIdentity = identity,
        )
    }

    /**
     * Validates one paid authorization before it can enter the media path.
     *
     * Sample metadata may arrive together with an authorized full file, so the
     * preview flags are checked after the entitlement flags, and the finished
     * URL must not point at a `_preview_` object.
     *
     * The returned `requiresReward` is only a placeholder: the caller knows
     * whether this authorization consumed listening time and sets the flag on
     * the audio it hands to the player or the downloader.
     */
    private fun paidAudio(metadata: JSONObject, trackId: String, albumId: String): ResolvedAudio {
        if (metadata.opt("ret") != null && metadata.optInt("ret") != 0) {
            AppLog.w("resolve", "paid metadata track=$trackId rejected ret=${metadata.opt("ret")}")
            throw XmlyException("permission_denied", PAID_HINT, definitive = true)
        }
        val returnedTrack = metadata.optString("trackId").ifEmpty { metadata.optString("id") }
        if (returnedTrack.isNotEmpty() && xmlyIdentifier(returnedTrack) != xmlyIdentifier(trackId)) {
            throw XmlyException("id_mismatch", "返回的声音 ID 不匹配", definitive = true)
        }
        if (albumId.isNotEmpty() && metadata.optString("albumId").isNotEmpty() &&
            xmlyIdentifier(metadata.optString("albumId")) != xmlyIdentifier(albumId)
        ) {
            throw XmlyException("id_mismatch", "返回的专辑 ID 不匹配", definitive = true)
        }
        if (metadata.opt("isAuthorized") != true) {
            AppLog.w(
                "resolve",
                "paid metadata track=$trackId unauthorized isPaid=${metadata.opt("isPaid")} " +
                    "isAuthorized=${metadata.opt("isAuthorized")} isPreview=${metadata.opt("isPreview")}",
            )
            throw XmlyException("permission_denied", PAID_HINT, definitive = true)
        }
        if (metadata.opt("isPreview") == true || metadata.opt("isTrial") == true) {
            AppLog.w(
                "resolve",
                "paid metadata track=$trackId preview isPreview=${metadata.opt("isPreview")} " +
                    "isTrial=${metadata.opt("isTrial")}",
            )
            throw XmlyException("preview_only", "仅获得试听音频，不能下载完整声音", definitive = true)
        }
        val url = XmlyCrypto.paidMediaUrl(metadata, credentials?.uid ?: "")
        val uri = mediaUri(url)
        if (java.net.URI(uri).path.orEmpty().lowercase().contains("_preview_")) {
            throw XmlyException("preview_only", "仅获得试听音频，不能下载完整声音", definitive = true)
        }
        // The official parser always selects the default 64 kbit object, not the
        // requested quality; the file extension is the only honest label.
        val quality = if (java.net.URI(uri).path.orEmpty().endsWith(".m4a")) "m4a_64" else "mp3_64"
        val track = trackFromApi(metadata.toPlainMap()) ?: Track(trackId)
        return ResolvedAudio(
            url = uri,
            requiresReward = false,
            track = track,
            actualQuality = quality,
            accountIdentity = identity,
        )
    }

    private fun trackInfoMap(id: String, reward: Quota? = null): Map<String, Any?> {
        val account = credentials
        if (account == null) {
            // Anonymous callers use the public endpoint; the signed mobile one
            // rejects unauthenticated requests with HTTP 405.
            val payload = http.get(
                mobile,
                "/mobile/track/$id",
                query = mapOf("device" to "android"),
            )
            // The public endpoint returns the track object at the top level;
            // the signed one wraps it in `data`.
            return matchingInfo(payload.optJSONObject("data") ?: payload, id)
        }
        val params = linkedMapOf<String, Any>("device" to "android", "trackId" to id)
        if (reward != null) {
            // a1 is the listening balance the server is asked to trust. A balance
            // above one day is out of the range it accepts and the call comes back
            // rejected, which looked like "the second album stopped working" once
            // the daily allowance had accumulated. Clamp it to one day.
            params["a1"] = if (reward.newDevice) {
                "1"
            } else {
                reward.remainingSeconds.coerceIn(0, com.makizhang.yueting.model.MAX_USAGE_SECONDS).toString()
            }
            params["a2"] = clock().toEpochMilli().toString()
            params["a3"] = "0"
        }
        val encrypted = XmlyCrypto.encrypt(JSONObject(params).toString(), XmlyCrypto.playKey)
        val payload = try {
            http.postJson(
                mobile,
                "/fmobile-track/fmobile/track/v2/baseInfo",
                json = mapOf("data" to encrypted),
                credentials = account,
                signed = true,
                readOnly = true,
            )
        } catch (error: XmlyException) {
            // A stored token can go stale. The reference client falls back to
            // the public endpoint so free episodes still resolve without login;
            // paid authorization still requires a valid login below.
            if (error.code == "login_expired" && reward == null) {
                AppLog.w("resolve", "signed baseInfo track=$id login_expired; using public endpoint")
                val publicPayload = http.get(mobile, "/mobile/track/$id", query = mapOf("device" to "android"))
                return matchingInfo(publicPayload.optJSONObject("data") ?: publicPayload, id)
            }
            throw error
        }
        val body = payload.opt("data") as? String
            ?: throw XmlyException("invalid_authorization", "授权声音信息无效")
        val decoded = try {
            JSONObject(XmlyCrypto.decrypt(body, XmlyCrypto.playKey))
        } catch (_: Exception) {
            throw XmlyException("invalid_authorization", "授权声音信息无效")
        }
        var info: Any? = decoded.opt("trackInfo")
        if (info is String) info = runCatching { JSONObject(info as String) }.getOrNull()
        val objectInfo = info as? JSONObject
            ?: throw XmlyException("invalid_authorization", "授权声音信息无效")
        return matchingInfo(objectInfo, id)
    }

    private fun matchingInfo(data: JSONObject?, id: String): Map<String, Any?> {
        if (data == null) throw XmlyException("missing_track", "声音信息缺失")
        val map = data.toPlainMap()
        val returned = (map["trackId"] ?: map["id"] ?: "").toString()
        if (returned.isNotEmpty() && xmlyIdentifier(returned) != id) {
            throw XmlyException("id_mismatch", "声音信息不匹配")
        }
        return map
    }

    // ------------------------------------------------------------------ billing

    override fun quota(identity: String): Quota = activity("config", null)

    override fun debit(identity: String, seconds: Int, operationId: String): Quota {
        if (seconds < 1) throw XmlyException("invalid_duration", "听时必须为正整数秒", definitive = true)
        return activity("report", seconds)
    }

    /**
     * Dumps every field the listening-time endpoint returns, decrypted.
     *
     * The client only consumes `availableListenDuration` and `newDevice`, so a
     * change or an extra field on the server side stays invisible. This exists
     * to look at the whole payload without guessing.
     */
    fun quotaDiagnostics(): String {
        val account = credentials ?: throw XmlyException("login_required", "请先登录", definitive = true)
        val params = linkedMapOf(
            "deviceId" to account.deviceId,
            "timestamp" to clock().toEpochMilli().toString(),
            "uid" to account.uid,
        )
        val body = linkedMapOf<String, Any?>()
        params.forEach { (key, value) -> if (key != "uid") body[key] = value }
        body["signature"] = XmlyCrypto.activitySignature(params)
        val payload = http.postJson(
            mobile,
            "/lite-mobile/audi/func/v1/config",
            json = body,
            credentials = account,
            readOnly = true,
            responseLimit = XmlyHttp.MAX_RESPONSE_BYTES,
        )
        val data = payload.optJSONObject("data")
        return buildString {
            appendLine("ret=${payload.opt("ret")}  msg=${payload.optString("msg")}")
            appendLine("uid=${account.uid}  device=${account.deviceId.takeLast(6)}")
            if (data == null) {
                append("data 为空")
                return@buildString
            }
            appendLine("data 字段：")
            val keys = data.keys().asSequence().toList().sorted()
            for (key in keys) {
                val raw = data.opt(key)
                append("  ").append(key).append(" = ")
                if (raw is String) {
                    val plain = runCatching { XmlyCrypto.decrypt(raw, XmlyCrypto.durationKey) }.getOrNull()
                    if (plain != null) {
                        append(plain)
                    } else {
                        append("(未按听时密钥解出) ").append(raw.take(48))
                    }
                } else {
                    append(raw)
                }
                appendLine()
            }
        }
    }

    private fun activity(name: String, seconds: Int?): Quota {
        val account = credentials ?: throw XmlyException("login_required", "请先登录", definitive = true)
        val params = linkedMapOf(
            "deviceId" to account.deviceId,
            "timestamp" to clock().toEpochMilli().toString(),
            "uid" to account.uid,
        )
        seconds?.let { params["duration"] = it.toString() }
        val signature = XmlyCrypto.activitySignature(params)
        // The lite client posts this endpoint as JSON; a form body is rejected
        // with ret=-100 even when the signature is correct.
        val body = linkedMapOf<String, Any?>()
        params.forEach { (key, value) -> if (key != "uid") body[key] = value }
        body["signature"] = signature
        val payload = synchronized(activityLock) {
            http.postJson(
                mobile,
                "/lite-mobile/audi/func/v1/$name",
                json = body,
                credentials = account,
                readOnly = name == "config",
                responseLimit = XmlyHttp.MAX_RESPONSE_BYTES,
            )
        }
        val data = payload.optJSONObject("data") ?: throw XmlyException("invalid_quota", "听时信息缺失或已过期")
        fun decode(field: String): String {
            val raw = data.opt(field) as? String ?: throw XmlyException("invalid_quota", "听时信息缺失或已过期")
            return try {
                val plain = XmlyCrypto.decrypt(raw, XmlyCrypto.durationKey)
                val divider = plain.lastIndexOf('|')
                if (divider < 0) throw IllegalArgumentException("no divider")
                val stamp = plain.substring(divider + 1).toLong()
                if (kotlin.math.abs(clock().toEpochMilli() - stamp) >= 180_000) {
                    throw IllegalArgumentException("stale")
                }
                plain.substring(0, divider)
            } catch (_: Exception) {
                throw XmlyException("invalid_quota", "听时信息缺失或已过期")
            }
        }
        var newDevice = false
        if (name == "config") {
            val flag = decode("newDevice")
            if (flag != "true" && flag != "false") throw XmlyException("invalid_quota", "设备授权信息无效")
            newDevice = flag == "true"
        }
        val remaining = if (newDevice && !data.has("availableListenDuration")) 0 else decode("availableListenDuration").toIntOrNull()
        if (remaining == null || remaining < 0) throw XmlyException("invalid_quota", "听时余额无效")
        AppLog.d(
            "billing",
            "activity=$name acct=${accountTag()} newDevice=$newDevice remaining=$remaining",
        )
        return Quota(remaining, newDevice, clock())
    }

    // ------------------------------------------------------------------ helpers

    private fun paging(page: Int, pageSize: Int, maxPageSize: Int = 50) {
        if (page < 1 || page > 10000 || pageSize < 1 || pageSize > maxPageSize) {
            throw XmlyException("invalid_page", "页码范围为 1..10000，每页 1..$maxPageSize", definitive = true)
        }
    }

    private fun total(value: Any?, message: String): Int {
        val number = when (value) {
            is Number -> value.toDouble()
            is String -> value.toDoubleOrNull()
            else -> null
        } ?: throw XmlyException("invalid_page", message)
        if (!number.isFinite() || number < 0 || number != kotlin.math.floor(number)) {
            throw XmlyException("invalid_page", message)
        }
        return number.toInt()
    }

    /**
     * Episode ordinal as reported by the service.
     *
     * Different endpoints spell the field differently and some podcasts return
     * disagreeing values for the same episode. Taking the first present field
     * keeps the page usable; the alternative was failing the whole album with an
     * error banner, which is what subscribed shows used to hit.
     */
    private fun albumOrder(raw: Map<String, Any?>): Int? {
        for (key in listOf("orderNo", "orderNum", "order_no")) {
            xmlyPositive(raw[key])?.let { return it }
        }
        return null
    }

    private fun albumFromApi(raw: Map<String, Any?>, id: String, total: Int = 0): Album = Album(
        rawId = id,
        title = (raw["albumTitle"] ?: raw["album_title"] ?: raw["title"] ?: "").toString(),
        artist = (raw["nickname"] ?: raw["artist"] ?: "").toString(),
        intro = (raw["intro"] ?: "").toString(),
        coverUrl = coverUrl(raw),
        total = total,
        raw = publicRaw(raw),
    )

    private fun commentFromApi(raw: org.json.JSONObject?): Comment? {
        if (raw == null) return null
        val content = raw.optString("content").trim()
        // Deleted or system-only entries come back with an empty body.
        if (content.isEmpty()) return null
        val replies = raw.optJSONArray("replies")
        val nested = ArrayList<Comment>(replies?.length() ?: 0)
        if (replies != null) {
            for (index in 0 until replies.length()) {
                commentFromApi(replies.optJSONObject(index))?.let { nested.add(it) }
            }
        }
        return Comment(
            id = raw.opt("id")?.toString()?.takeIf { it.isNotEmpty() && it != "null" } ?: "",
            uid = raw.opt("uid")?.toString()?.takeIf { it != "null" } ?: "",
            nickname = raw.optString("nickname"),
            avatarUrl = commentAvatar(raw.optString("smallHeader")),
            content = content,
            createdAt = raw.optString("createAt"),
            likes = raw.optInt("likes", 0),
            replyCount = raw.optInt("replyCount", 0),
            replies = nested,
        )
    }

    private fun commentAvatar(value: String): String? {
        if (value.isEmpty()) return null
        val normalized = if (value.startsWith("//")) "https:$value" else value
        return normalized.takeIf { it.startsWith("https://") }
    }

    private fun trackFromApi(
        raw: Map<String, Any?>,
        albumId: String = "",
        officialPosition: Int? = null,
    ): Track? {
        val id = (raw["trackId"] ?: raw["id"] ?: "").toString()
        if (id.isEmpty()) return null
        val rawMap = LinkedHashMap<String, Any?>(raw)
        if (officialPosition != null) rawMap["officialPosition"] = officialPosition
        val resolvedAlbum = albumId.ifEmpty { (raw["albumId"] ?: raw["album_id"] ?: "").toString() }
        return Track(
            rawId = id,
            title = (raw["title"] ?: "").toString(),
            artist = (raw["nickname"] ?: "").toString(),
            album = (raw["albumTitle"] ?: raw["album_title"] ?: "").toString(),
            albumId = resolvedAlbum,
            duration = (raw["duration"] as? Number)?.toDouble() ?: 0.0,
            orderNo = officialPosition ?: xmlyPositive(raw["orderNo"] ?: raw["orderNum"] ?: raw["order_no"]),
            episode = xmlyPositive(raw["episode"]),
            isPaid = raw["isPaid"] as? Boolean ?: raw["is_paid"] as? Boolean,
            isAuthorized = raw["isAuthorized"] as? Boolean,
            coverUrl = coverUrl(raw),
            intro = (raw["intro"] ?: "").toString(),
            raw = publicRaw(rawMap),
        ).also { t -> synchronized(metadata) { metadata[t.number] = t } }
    }

    companion object {
        const val MOBILE = "https://mobile.ximalaya.com"

        /**
         * Serializes quota/report calls: two identical activity requests in the
         * same few milliseconds are answered with ret=-101, which used to make
         * a download pause itself when playback and billing resolved together.
         */
        private val activityLock = Any()

        /** Web origin, used by the endpoints the website itself calls. */
        const val WEB = "https://www.ximalaya.com"
        const val COLLECTOR = "https://xdcs-collector.ximalaya.com"

        /**
         * Headers the collector origin requires on every request.
         *
         * Its history merge answers HTTP 500 without the lite app agent, and the
         * POST helpers used to drop the whole header set, so progress never
         * synced while the read path kept working.
         */
        fun originHeaders(origin: String): Map<String, String> =
            if (origin == COLLECTOR) {
                mapOf("User-Agent" to "ting_3.4.10.3(Android,30)", "Accept" to "*/*")
            } else {
                emptyMap()
            }

        /** The comment service rejects larger pages. */
        const val MAX_COMMENT_PAGE_SIZE = 30

        /** How many catalogue pages a single locate request may fetch at once. */
        const val PARALLEL_PAGE_FETCH = 4
        const val WELFARE = "https://m.ximalaya.com"

        /** Paid-media host; only the charge path answers with a full file URL. */
        const val PAID = "https://mpaywsa.ximalaya.com"

        /**
         * History query host. The mobile host answers the history route with
         * rejections; the reference client reads it here.
         */
        const val CACHED_ALBUM = "https://mobwsa.ximalaya.com"

        /**
         * Shown when a paid episode is refused. The upstream client asks for a
         * screenshot of the same episode playing in the official app, because
         * that is the only way to tell a protocol change from an entitlement
         * problem.
         */
        const val PAID_HINT = "未获得付费声音的完整权限；如官方极速版可正常播放，请截图反馈"
        const val ANONYMOUS = "anonymous"
        const val MAIN_APP_UA = "ting_v9.4.32_c5(CFNetwork, iOS)"
        const val ANONYMOUS_MAIN_APP_COOKIE =
            "1&_device=android&a1b2c3d4-e5f6-4789-abcd-ef0123456789&9.4.32; " +
                "channel=and-d10; impl=com.ximalaya.ting.android; appid=1463"
        val QUALITIES = listOf("m4a_128", "m4a_64", "mp3_64", "mp3_32", "m4a_24")
    }
}

/** Official per-album intro/outro skip segment returned by Ximalaya (milliseconds). */
data class AlbumSkipSegment(
    val albumId: String,
    val headMs: Int,
    val tailMs: Int,
    val recommendHeadMs: Int,
    val recommendTailMs: Int,
    val hasRecommend: Boolean,
) {
    val effectiveHeadMs: Int
        get() = if (hasRecommend && recommendHeadMs > 0) recommendHeadMs else headMs

    val effectiveTailMs: Int
        get() = if (hasRecommend && recommendTailMs > 0) recommendTailMs else tailMs

    val hasAnySkip: Boolean
        get() = effectiveHeadMs > 0 || effectiveTailMs > 0
}

/** Converts the JSON tree into plain maps so the model layer stays JSON free. */
internal fun JSONObject.toPlainMap(): Map<String, Any?> =
    keys().asSequence().associateWith { key ->
        when (val value = opt(key)) {
            JSONObject.NULL -> null
            is JSONObject -> value.toPlainMap()
            is JSONArray -> (0 until value.length()).map { value.opt(it) }
            else -> value
        }
    }
