package eu.kanade.tachiyomi

/** What extensions may ask about the app that runs them. */
object AppInfo {
    fun getVersionCode(): Int = 1

    fun getVersionName(): String = "Zangetsu"

    fun getSupportedImageMimeTypes(): List<String> =
        listOf("image/jpeg", "image/png", "image/gif", "image/webp")
}
