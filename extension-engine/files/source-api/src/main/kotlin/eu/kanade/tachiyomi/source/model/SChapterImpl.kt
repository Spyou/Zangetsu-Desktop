@file:Suppress("PropertyName")

package eu.kanade.tachiyomi.source.model

import kotlinx.serialization.json.JsonObject

/** Keeps what older extensions set and what newer ones set the same. */
class SChapterImpl : SChapter {

    override lateinit var url: String

    override lateinit var name: String

    override var thumbnail: SChapter.Thumbnail? = null

    override var volume: String? = "nan"

    override var number: String? = "nan"

    @Deprecated("Provide SChapter.number instead")
    override var chapter_number: Float
        get() = number?.toFloatOrNull()?.takeIf { it.isFinite() } ?: if (number == null) -2f else -1f
        set(value) {
            number = when {
                value == -2f -> null
                value.isFinite() && value > -1f -> value.toString()
                else -> "nan"
            }
        }

    override var scanlators: List<String> = emptyList()

    @Deprecated("Provide SChapter.scanlators instead")
    override var scanlator: String?
        get() = scanlators.joinToString().ifEmpty { null }
        set(value) {
            scanlators = listOfNotNull(value?.trim()?.ifEmpty { null })
        }

    override var date_upload: Long = 0

    override var language: String? = null

    override var contentAccess: SChapter.ContentAccess = SChapter.ContentAccess.Open

    override var note: String? = null

    override var stats: SChapter.Stats = SChapter.Stats()

    override var hasMusic: Boolean = false

    override var memo: JsonObject = JsonObject(emptyMap())
}
