package miwayomi.zangetsu

import android.app.Application as AndroidApplication
import android.content.SharedPreferences
import androidx.preference.EditTextPreference
import androidx.preference.ListPreference
import androidx.preference.MultiSelectListPreference
import androidx.preference.Preference
import androidx.preference.PreferenceGroup
import androidx.preference.PreferenceScreen
import androidx.preference.TwoStatePreference
import eu.kanade.tachiyomi.animesource.AnimeSource
import eu.kanade.tachiyomi.animesource.ConfigurableAnimeSource
import eu.kanade.tachiyomi.animesource.model.SAnime
import eu.kanade.tachiyomi.animesource.model.SEpisode
import eu.kanade.tachiyomi.animesource.model.Video
import eu.kanade.tachiyomi.animesource.online.AnimeHttpSource
import eu.kanade.tachiyomi.animesource.sourcePreferences
import eu.kanade.tachiyomi.network.CfResolvedUa
import eu.kanade.tachiyomi.network.CloudflareChallengeException
import eu.kanade.tachiyomi.network.NetworkHelper
import eu.kanade.tachiyomi.source.CatalogueSource
import eu.kanade.tachiyomi.source.ConfigurableSource
import eu.kanade.tachiyomi.source.MangaSource
import eu.kanade.tachiyomi.source.model.Page
import eu.kanade.tachiyomi.source.model.SChapter
import eu.kanade.tachiyomi.source.model.SManga
import eu.kanade.tachiyomi.source.online.HttpSource
import eu.kanade.tachiyomi.source.sourcePreferences
import io.ktor.http.HttpStatusCode
import io.ktor.serialization.kotlinx.json.json
import io.ktor.server.application.Application
import io.ktor.server.application.install
import io.ktor.server.plugins.contentnegotiation.ContentNegotiation
import io.ktor.server.request.receive
import io.ktor.server.response.respond
import io.ktor.server.routing.get
import io.ktor.server.routing.post
import io.ktor.server.routing.routing
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import miwayomi.extension.ExtensionManager
import miwayomi.source.AnimeSourceManager
import miwayomi.source.MangaSourceManager
import okhttp3.Cookie
import okhttp3.Headers
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject
import uy.kohesive.injekt.Injekt
import uy.kohesive.injekt.api.get
import java.io.File
import java.net.URI
import java.net.URLEncoder
import java.util.Base64
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/** Runs what the app asks for on the loaded Mihon and Aniyomi extensions. */
private class DesktopBridge {
    val extensions = Injekt.get<ExtensionManager>()
    val manga = Injekt.get<MangaSourceManager>()
    val anime = Injekt.get<AnimeSourceManager>()
    val network = Injekt.get<NetworkHelper>()

    /** Chapters as the source made them, because some keep extra data in them. */
    val chapterCache = ConcurrentHashMap<String, SChapter>()

    /** Pages by the address we gave the app: the source knows how to load them. */
    val shownPages = ConcurrentHashMap<String, Page>()

    /** One update at a time for each manga: details and chapters share state. */
    val mangaLocks = ConcurrentHashMap<String, Mutex>()

    fun JsonObject.str(key: String, fallback: String = ""): String =
        get(key)?.jsonPrimitive?.contentOrNull ?: fallback

    fun JsonObject.flag(key: String): Boolean =
        get(key)?.jsonPrimitive?.booleanOrNull ?: true

    suspend fun invoke(kind: String, method: String, args: JsonObject): Any? {
        when (method) {
            "installExtension" -> {
                val apk = File(args.str("apkPath"))
                require(apk.isFile && apk.extension.equals("apk", ignoreCase = true)) {
                    "Extension APK is missing"
                }
                val loaded = extensions.load(apk)
                require(if (kind == "mihon") loaded.manga > 0 else loaded.anime > 0) {
                    "Extension could not create a compatible $kind source. Check extension-engine.log."
                }
                return null
            }

            "loadInstalled" -> {
                File(args.str("dir"))
                    .listFiles { f -> f.extension.equals("apk", ignoreCase = true) }
                    ?.forEach { apk ->
                        runCatching { extensions.load(apk) }
                            .onFailure { it.printStackTrace(System.err) }
                    }
                return null
            }

            "uninstallExtension" -> {
                extensions.uninstall(args.str("pkg"))
                return null
            }

            // Lets go of the files, so that Windows can replace them.
            "prepareExtensionUpdate" -> {
                extensions.unload(args.str("pkg"))
                return null
            }

            "listSources" -> return listSources(kind)

            "clearHttpCache" -> {
                network.client.cache?.evictAll()
                return "ok"
            }

            "importCookies" -> {
                importCookies(args)
                return null
            }

            "imageCookie" -> {
                val url = args.str("url").toHttpUrl()
                val cookies = network.cookieJar.loadForRequest(url)
                if (cookies.isEmpty()) return emptyMap<String, String>()
                return mapOf(
                    "Cookie" to cookies.joinToString("; ") { "${it.name}=${it.value}" },
                    "User-Agent" to (CfResolvedUa.get(url.host) ?: network.defaultUserAgentProvider()),
                )
            }
        }

        val id = args.str("sourceId").toLong()
        val source: Any = if (kind == "mihon") {
            requireNotNull(manga.get(id)) { "Manga source not found" }
        } else {
            requireNotNull(anime.get(id)) { "Anime source not found" }
        }

        return when (method) {
            "hasSourceSettings" -> source is ConfigurableSource || source is ConfigurableAnimeSource
            "readSourceSettings" -> readPrefs(source)
            "writeSourceSetting" -> writePref(source, args.str("key"), args["value"] ?: JsonNull)
            "openSourceSettings" -> error("This extension needs an Android-only settings screen")
            "getImage" -> getImage(source, args.str("url"))
            "webUrl" -> webUrl(source, args)
            else -> if (kind == "mihon") {
                mangaCall(source as MangaSource, method, args)
            } else {
                animeCall(source as AnimeSource, method, args)
            }
        }
    }

    fun listSources(kind: String): String {
        val sources: List<Any> = if (kind == "mihon") manga.all() else anime.all()
        return sources.map<Any, Map<String, Any?>> { source ->
            val id = if (source is MangaSource) source.id else (source as AnimeSource).id
            val pkg = extensions.pkgOf(id)
            val meta = extensions.loaded.firstOrNull { it.meta.pkgName == pkg }?.meta
            val headers = runCatching {
                when (source) {
                    is HttpSource -> source.headers
                    is AnimeHttpSource -> source.headers
                    else -> null
                }
            }.getOrNull()
            mapOf(
                "id" to id,
                "name" to if (source is MangaSource) source.name else (source as AnimeSource).name,
                "lang" to if (source is MangaSource) source.lang else (source as AnimeSource).lang,
                "pkg" to pkg,
                "baseUrl" to baseUrlOf(source),
                "headers" to (headers?.toMultimap()?.mapValues { it.value.first() } ?: emptyMap()),
                "nsfw" to (meta?.isNsfw == true),
                "version" to (meta?.versionName ?: ""),
                "versionCode" to (meta?.versionCode ?: 0L),
            )
        }.jsonValue().toString()
    }

    fun baseUrlOf(source: Any): String = when (source) {
        is HttpSource -> source.baseUrl
        is AnimeHttpSource -> source.baseUrl
        else -> ""
    }

    /** Takes over the cookies of the app's own Cloudflare window. */
    fun importCookies(args: JsonObject) {
        val url = args.str("url").toHttpUrl()
        val given = args["cookies"] as? JsonArray ?: JsonArray(emptyList())
        val cookies = given.mapNotNull { element ->
            runCatching {
                val data = element.jsonObject
                val builder = Cookie.Builder()
                    .name(data.str("name"))
                    .value(data.str("value"))
                val domain = data.str("domain").trimStart('.')
                // A cookie may only be for the site it came from.
                require(domain.isEmpty() || url.host == domain || url.host.endsWith(".$domain"))
                if (domain.isEmpty()) builder.hostOnlyDomain(url.host) else builder.domain(domain)
                builder.path(data.str("path", "/").ifEmpty { "/" })
                if (data["secure"]?.jsonPrimitive?.booleanOrNull == true) builder.secure()
                if (data["httpOnly"]?.jsonPrimitive?.booleanOrNull == true) builder.httpOnly()
                data["expires"]?.jsonPrimitive?.longOrNull?.let { builder.expiresAt(it) }
                builder.build()
            }.getOrNull()
        }
        network.cookieJar.saveFromResponse(url, cookies)
        // Cloudflare ties its cookie to the browser that solved the check.
        CfResolvedUa.set(url.host, args.str("userAgent"))
    }

    /** Downloads a picture with the source's own client and headers, as base64. */
    suspend fun getImage(source: Any, key: String): String {
        val client = when (source) {
            is HttpSource -> source.client
            is AnimeHttpSource -> source.client
            else -> network.client
        }
        val headers = when (source) {
            is HttpSource -> source.headers
            is AnimeHttpSource -> source.headers
            else -> Headers.Builder().build()
        }
        val page = shownPages[key]
        if (page != null && source is HttpSource) {
            if (page.imageUrl.isNullOrBlank()) page.imageUrl = source.getImageUrl(page)
            return source.getImage(page).use { response ->
                check(response.isSuccessful) { "Image HTTP ${response.code}" }
                Base64.getEncoder().encodeToString(requireNotNull(response.body).bytes())
            }
        }
        val request = Request.Builder().url(key).headers(headers).build()
        return client.newBuilder().callTimeout(40, TimeUnit.SECONDS).build()
            .newCall(request).execute().use { response ->
                check(response.isSuccessful) { "Image HTTP ${response.code}" }
                Base64.getEncoder().encodeToString(requireNotNull(response.body).bytes())
            }
    }

    /** The address to open in a normal browser. */
    fun webUrl(source: Any, args: JsonObject): String {
        if (source is HttpSource) {
            val chapterUrl = args.str("chapterUrl")
            if (chapterUrl.isNotEmpty()) {
                val chapter = chapterCache["${source.id}:$chapterUrl"]
                    ?: SChapter.create().apply { url = chapterUrl; name = "" }
                return source.getChapterUrl(chapter)
            }
            val mangaUrl = args.str("mangaUrl", args.str("url"))
            if (mangaUrl.isNotEmpty()) {
                return source.getMangaUrl(SManga.create().apply { url = mangaUrl; title = "" })
            }
        }
        return URI("${baseUrlOf(source).trimEnd('/')}/")
            .resolve(args.str("chapterUrl", args.str("url")))
            .toString()
    }

    suspend fun mangaCall(source: MangaSource, method: String, args: JsonObject): String {
        val catalog = source as? CatalogueSource
        val url = args.str("url")
        val page = args.str("page", "1").toInt()
        val title = SManga.create().also {
            it.url = url
            it.title = ""
        }
        return when (method) {
            "getPopular" -> MihonJson.mangasToJson(requireNotNull(catalog).getPopularManga(page).mangas)
            "getLatest" -> MihonJson.mangasToJson(requireNotNull(catalog).getLatestUpdates(page).mangas)
            "getFilterList" -> MihonFilterJson.filterListToJson(requireNotNull(catalog).getFilterList())
            "search" -> {
                val filters = requireNotNull(catalog).getFilterList()
                if (args.str("filters").isNotEmpty()) {
                    MihonFilterJson.applySelectionJson(filters, args.str("filters"))
                }
                MihonJson.mangasToJson(catalog.getSearchManga(page, args.str("query"), filters).mangas)
            }
            "getDetails", "getChapters" -> {
                val lock = mangaLocks.computeIfAbsent("${source.id}:$url") { Mutex() }
                lock.withLock {
                    val update = source.getMangaUpdate(
                        title,
                        emptyList(),
                        fetchDetails = method == "getDetails",
                        fetchChapters = method == "getChapters",
                    )
                    if (method == "getDetails") {
                        MihonJson.mangaToJson(update.manga()).apply { put("url", url) }.toString()
                    } else {
                        val chapters = update.chapters()
                        chapters.forEach { chapterCache["${source.id}:${it.url}"] = it }
                        MihonJson.chaptersToJson(chapters)
                    }
                }
            }
            "getPages" -> {
                val chapter = chapterCache["${source.id}:$url"]
                    ?: SChapter.create().also {
                        it.url = url
                        it.name = ""
                    }
                val pages = source.getPageList(chapter)
                if (shownPages.size > 8000) shownPages.clear()
                val result = JSONArray()
                pages.forEachIndexed { index, item ->
                    val data = MihonJson.pageToJson(item)
                    if (source is HttpSource) {
                        // Some are only looked up later, and some only mean something to
                        // the source. Those get an address of ours.
                        val key = item.imageUrl?.takeIf { it.startsWith("http") }
                            ?: "https://zangetsu.invalid/page/${source.id}/" +
                                "${URLEncoder.encode(url, "UTF-8")}/$index"
                        shownPages[key] = item
                        data.put("imageUrl", key)
                    }
                    data.put("headers", JSONObject().put("x-mihon-src", source.id.toString()))
                    result.put(data)
                }
                result.toString()
            }
            else -> error("Unsupported Mihon operation: $method")
        }
    }

    suspend fun animeCall(source: AnimeSource, method: String, args: JsonObject): String {
        val url = args.str("url")
        val page = args.str("page", "1").toInt()
        val title = SAnime.create().also {
            it.url = url
            it.title = ""
        }
        val episode = SEpisode.create().also {
            it.url = url
            it.name = ""
        }
        return when (method) {
            "getPopular" -> AniyomiJson.animesToJson(source.getPopularAnime(page).animes)
            "getLatest" -> AniyomiJson.animesToJson(source.getLatestUpdates(page).animes)
            "getFilterList" -> AniyomiFilterJson.filterListToJson(source.getFilterList())
            "search" -> {
                val filters = source.getFilterList()
                if (args.str("filters").isNotEmpty()) {
                    AniyomiFilterJson.applySelectionJson(filters, args.str("filters"))
                }
                AniyomiJson.animesToJson(source.getSearchAnime(page, args.str("query"), filters).animes)
            }
            "getDetails" ->
                AniyomiJson.animeToJson(source.getAnimeDetails(title)).apply { put("url", url) }.toString()
            "getEpisodes" -> AniyomiJson.episodesToJson(source.getEpisodeList(title))
            "getAnimeEpisodeUpdate" -> AniyomiJson.episodeUpdateToJson(
                source.getAnimeEpisodeUpdate(
                    title,
                    source.getEpisodeList(title),
                    args.flag("fetchDetails"),
                    args.flag("fetchEpisodes"),
                ),
            )
            "getAnimeSeasonUpdate" -> AniyomiJson.seasonUpdateToJson(
                source.getAnimeSeasonUpdate(
                    title,
                    runCatching { source.getSeasonList(title) }.getOrDefault(emptyList()),
                    args.flag("fetchDetails"),
                    args.flag("fetchSeasons"),
                ),
            )
            "getVideoList" -> {
                // Older extensions answer with videos, newer ones with hosters.
                val legacy = runCatching { source.getVideoList(episode) }.getOrElse {
                    if (it is CloudflareChallengeException) throw it
                    emptyList()
                }
                if (legacy.isNotEmpty()) return AniyomiJson.videosToJson(ready(source, legacy))
                val hosters = source.getHosterList(episode)
                val videos = if (hosters.isNotEmpty()) {
                    hosters.flatMap { it.videoList ?: source.getVideoList(it) }
                } else {
                    source.getVideoList(episode)
                }
                AniyomiJson.videosToJson(ready(source, videos))
            }
            else -> error("Unsupported Aniyomi operation: $method")
        }
    }

    /** Some videos only get their address here. One that fails stays as it is. */
    suspend fun ready(source: AnimeSource, videos: List<Video>): List<Video> = coroutineScope {
        videos.map { video ->
            async {
                if (video.initialized || source !is AnimeHttpSource) {
                    video
                } else {
                    runCatching { source.resolveVideo(video) }.getOrNull() ?: video
                }
            }
        }.awaitAll()
    }

    fun prefs(source: Any): SharedPreferences? = when (source) {
        is ConfigurableSource -> source.sourcePreferences()
        is ConfigurableAnimeSource -> source.sourcePreferences()
        else -> null
    }

    fun screen(source: Any): PreferenceScreen {
        val screen = PreferenceScreen(Injekt.get<AndroidApplication>())
        when (source) {
            is ConfigurableSource -> source.setupPreferenceScreen(screen)
            is ConfigurableAnimeSource -> source.setupPreferenceScreen(screen)
        }
        return screen
    }

    fun flatten(group: PreferenceGroup): List<Preference> =
        (0 until group.getPreferenceCount()).flatMap {
            when (val p = group.getPreference(it)) {
                null -> emptyList()
                is PreferenceGroup -> flatten(p)
                else -> listOf(p)
            }
        }

    fun readPrefs(source: Any): List<Map<String, Any?>> {
        val saved = prefs(source) ?: return emptyList()
        return flatten(screen(source)).map { p ->
            val key = p.key ?: ""
            val entry = mutableMapOf<String, Any?>(
                "key" to key,
                "title" to p.title?.toString(),
                "summary" to p.summary?.toString(),
            )
            when (p) {
                is TwoStatePreference -> {
                    entry["type"] = "switch"
                    entry["value"] = saved.getBoolean(key, p.defaultValue as? Boolean ?: p.isChecked)
                }
                is EditTextPreference -> {
                    entry["type"] = "text"
                    entry["value"] = saved.getString(key, p.defaultValue as? String ?: p.text)
                }
                is ListPreference -> {
                    entry["type"] = "list"
                    entry["value"] = saved.getString(key, p.defaultValue as? String ?: p.value)
                    entry["entries"] = p.entries?.map { it.toString() }
                    entry["values"] = p.entryValues?.map { it.toString() }
                }
                is MultiSelectListPreference -> {
                    entry["type"] = "multi"
                    val default = (p.defaultValue as? Set<*>)?.map { it.toString() }?.toSet() ?: p.values
                    entry["value"] = saved.getStringSet(key, default)?.toList()
                    entry["entries"] = p.entries?.map { it.toString() }
                    entry["values"] = p.entryValues?.map { it.toString() }
                }
                else -> entry["type"] = "unknown"
            }
            entry
        }
    }

    fun writePref(source: Any, key: String, value: JsonElement): Boolean {
        val saved = prefs(source) ?: return false
        val pref = flatten(screen(source)).firstOrNull { it.key == key } ?: return false
        val decoded: Any = when (pref) {
            is TwoStatePreference -> value.jsonPrimitive.boolean
            is MultiSelectListPreference -> value.jsonArray.map { it.jsonPrimitive.content }.toSet()
            else -> value.jsonPrimitive.content
        }
        // The extension may refuse a value.
        if (pref.onPreferenceChangeListener?.onPreferenceChange(pref, decoded) == false) return false
        val editor = saved.edit()
        when (decoded) {
            is Boolean -> editor.putBoolean(key, decoded)
            is Set<*> -> editor.putStringSet(key, decoded.map { it.toString() }.toSet())
            else -> editor.putString(key, decoded.toString())
        }
        editor.apply()
        return true
    }
}

private fun Any?.jsonValue(): JsonElement = when (this) {
    null -> JsonNull
    is JsonElement -> this
    is Boolean -> JsonPrimitive(this)
    is Number -> JsonPrimitive(this)
    is String -> JsonPrimitive(this)
    is Map<*, *> -> JsonObject(entries.associate { it.key.toString() to it.value.jsonValue() })
    is Iterable<*> -> JsonArray(map { it.jsonValue() })
    else -> error("Cannot encode ${this::class}")
}

/**
 * The only two addresses the app uses. Every request must carry the key that the
 * app made for this run, so that other programs on the computer can't use them.
 */
fun Application.registerZangetsuBridge() {
    install(ContentNegotiation) {
        json(Json { ignoreUnknownKeys = true })
    }
    val token = requireNotNull(System.getenv("ZANGETSU_TOKEN"))
    val bridge = DesktopBridge()
    routing {
        get("/zangetsu/health") {
            if (call.request.headers["X-Zangetsu-Key"] != token) {
                call.respond(HttpStatusCode.Unauthorized)
                return@get
            }
            call.respond(mapOf("service" to "zangetsu-extensions", "version" to "1"))
        }
        post("/zangetsu/invoke") {
            if (call.request.headers["X-Zangetsu-Key"] != token) {
                call.respond(HttpStatusCode.Unauthorized)
                return@post
            }
            try {
                val body = call.receive<JsonObject>()
                val kind = body.getValue("kind").jsonPrimitive.content
                require(kind == "mihon" || kind == "aniyomi")
                val method = body.getValue("method").jsonPrimitive.content
                val args = body["args"] as? JsonObject ?: JsonObject(emptyMap())
                val result = withContext(Dispatchers.IO) { bridge.invoke(kind, method, args) }
                call.respond(mapOf("result" to result).jsonValue())
            } catch (e: Throwable) {
                val root = generateSequence(e) { it.cause }.last()
                root.printStackTrace(System.err)
                val challenge = generateSequence(e) { it.cause }
                    .filterIsInstance<CloudflareChallengeException>()
                    .firstOrNull()
                call.respond(
                    mapOf(
                        "error" to mapOf(
                            "code" to if (challenge != null) "CLOUDFLARE" else "EXTENSION",
                            "message" to (root.message ?: root.javaClass.simpleName),
                            "details" to challenge?.url,
                        ),
                    ).jsonValue(),
                )
            }
        }
    }
}
