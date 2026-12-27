package app.jambatan

import org.json.JSONArray
import org.json.JSONObject

fun JSONArray.objects() = (0 until length()).map(::getJSONObject)

private fun JSONObject.list(name: String) = optJSONArray(name)?.objects().orEmpty()

private fun JSONObject.text(name: String) = if (isNull(name)) null else optString(name).ifEmpty { null }

/** Lengths are micrometres. */
data class Size(val w: Int, val h: Int, val name: String? = null) {
    fun json(): JSONObject = JSONObject().put("w_um", w).put("h_um", h).apply { if (name != null) put("name", name) }

    /** The same paper, whichever way round it lies. */
    fun near(o: Size) = (close(w, o.w) && close(h, o.h)) || (close(w, o.h) && close(h, o.w))

    private fun close(a: Int, b: Int) = kotlin.math.abs(a - b) <= 1000

    companion object {
        fun of(o: JSONObject) = Size(o.getInt("w_um"), o.getInt("h_um"), o.text("name"))
    }
}

data class Choice(val id: String, val name: String, val blocked: Boolean)

/** A value that is typed instead of chosen. */
sealed class Typed(val prefix: String) {
    abstract fun accepts(v: String): Boolean

    class Number(val min: Double, val max: Double, val whole: Boolean, val unit: String) : Typed(CUSTOM) {
        override fun accepts(v: String) = v.toDoubleOrNull()?.let { it in min..max && (!whole || it % 1.0 == 0.0) } == true
    }

    class Text(val min: Int, val max: Int, val digits: Boolean, val secret: Boolean) : Typed(if (secret) SECRET else CUSTOM) {
        override fun accepts(v: String) = v.length in min..max && v.none(Char::isISOControl) && (!digits || v.all { it in '0'..'9' })
    }

    companion object {
        const val CUSTOM = "Custom."
        const val SECRET = "Secret."

        fun of(o: JSONObject): Typed? = when (o.optString("kind")) {
            "number" -> Number(o.getDouble("min"), o.getDouble("max"), o.optBoolean("whole"), o.optString("unit"))
            "text" -> Text(o.getInt("min"), o.getInt("max"), o.optBoolean("digits"), o.optBoolean("secret"))
            else -> null
        }

        /** What was typed, if [setting] is not one of the options. */
        fun inside(setting: String?) = when {
            setting == null -> null
            setting.startsWith(CUSTOM) -> setting.removePrefix(CUSTOM)
            setting.startsWith(SECRET) -> setting.removePrefix(SECRET)
            else -> null
        }
    }
}

data class Feature(
    val id: String,
    val name: String,
    val group: String,
    val section: String,
    val options: List<Choice>,
    val typed: Typed?,
    val default: String?,
)

data class Media(val name: String, val size: Size, val blocked: Boolean)

data class CustomRange(val minW: Int, val maxW: Int, val minH: Int, val maxH: Int) {
    fun accepts(s: Size) = fits(s.w, s.h) || fits(s.h, s.w)

    private fun fits(w: Int, h: Int) = w in minW - 500..maxW + 500 && h in minH - 500..maxH + 500
}

/** Everything the printer's driver on the computer offers. */
data class Caps(
    val features: List<Feature>,
    val media: List<Media>,
    val defaultMedia: Size?,
    val custom: CustomRange?,
    val maxCopies: Int,
    val margins: List<Int>,
    val presets: List<Pair<String, String>>,
) {
    fun feature(id: String) = features.find { it.id == id }

    fun named(s: Size) = media.filter { it.size.near(s) }.minByOrNull { if (it.name == s.name) 0 else 1 }

    companion object {
        fun of(o: JSONObject) = Caps(
            features = o.list("features").map { f ->
                Feature(
                    id = f.getString("id"),
                    name = f.optString("name"),
                    group = f.optString("group"),
                    section = f.optString("section"),
                    options = f.list("options").map { Choice(it.getString("id"), it.optString("name"), it.optBoolean("blocked")) },
                    typed = f.optJSONObject("value")?.let(Typed::of),
                    default = f.text("default"),
                )
            },
            media = o.list("media").map { Media(it.optString("name"), Size.of(it), it.optBoolean("blocked")) },
            defaultMedia = o.optJSONObject("default_media")?.let(Size::of),
            custom = o.optJSONObject("custom_media")?.let { CustomRange(it.getInt("min_w_um"), it.getInt("max_w_um"), it.getInt("min_h_um"), it.getInt("max_h_um")) },
            maxCopies = o.optInt("max_copies", 1).coerceAtLeast(1),
            margins = o.optJSONArray("margins_um")?.let { m -> (0 until m.length()).map(m::getInt) } ?: listOf(0, 0, 0, 0),
            presets = o.list("presets").map { it.getString("id") to it.getString("name") },
        )
    }
}

/** Only what differs from the settings on the computer. */
data class Settings(
    val copies: Int = 1,
    val media: Size? = null,
    val mediaFromDocument: Boolean = false,
    val orientation: String? = null,
    val scaling: String = "auto",
    val pages: String = "",
    val features: Map<String, String> = emptyMap(),
    val preset: String? = null,
) {
    fun json(): JSONObject = JSONObject().apply {
        put("copies", copies)
        if (media != null) put("media", media.json())
        if (mediaFromDocument) put("media_from_document", true)
        if (orientation != null) put("orientation", orientation)
        put("scaling", scaling)
        if (pages.isNotBlank()) put("pages", pages.trim())
        put("features", JSONObject(features))
        if (preset != null) put("preset", preset)
    }

    fun with(feature: String, value: String?) = copy(features = if (value == null) features - feature else features + (feature to value))

    companion object {
        fun of(o: JSONObject?) = if (o == null) Settings() else Settings(
            copies = o.optInt("copies", 1),
            media = o.optJSONObject("media")?.let(Size::of),
            mediaFromDocument = o.optBoolean("media_from_document"),
            orientation = o.text("orientation"),
            scaling = o.text("scaling") ?: "auto",
            pages = o.optString("pages"),
            features = o.optJSONObject("features")?.let { f -> f.keys().asSequence().associateWith(f::getString) }.orEmpty(),
            preset = o.text("preset"),
        )
    }
}

data class Printer(val id: String, val name: String, val state: String, val caps: Caps)

data class Host(
    val id: String,
    val name: String,
    val link: String,
    val via: String,
    val error: String,
    val printers: List<Printer>,
    /** What the user of this phone always wants, by printer. */
    val own: Map<String, Settings>,
) {
    companion object {
        fun of(o: JSONObject) = Host(
            id = o.getString("id"),
            name = o.optString("name"),
            link = o.optString("link"),
            via = o.optString("via"),
            error = o.optString("error"),
            printers = o.list("printers").map {
                val i = it.getJSONObject("info")
                Printer(i.getString("id"), i.optString("name"), i.optString("state"), Caps.of(it.getJSONObject("caps")))
            },
            own = o.optJSONObject("defaults")?.let { d -> d.keys().asSequence().associateWith { Settings.of(d.getJSONObject(it)) } }.orEmpty(),
        )
    }
}

data class Nearby(val id: String, val name: String, val known: Boolean) {
    companion object {
        fun of(o: JSONObject) = Nearby(o.getString("id"), o.optString("name"), o.optBoolean("known"))
    }
}

data class Job(
    val id: String,
    val name: String,
    val printer: String,
    val state: String,
    val message: String,
    val warnings: List<String>,
    val pin: String?,
    val size: Long,
    val sent: Long,
    val sheets: Int,
    val at: Long,
) {
    /** Not with the computer yet. */
    val leaving get() = state == "waiting" || state == "sending"
    val over get() = state in setOf("done", "failed", "cancelled", "interrupted", "held")

    companion object {
        fun of(o: JSONObject) = Job(
            id = o.getString("id"),
            name = o.optString("doc_name"),
            printer = o.optString("printer_name"),
            state = o.getString("state"),
            message = o.optString("message"),
            warnings = o.optJSONArray("warnings")?.let { w -> (0 until w.length()).map(w::getString) }.orEmpty(),
            pin = o.text("pin"),
            size = o.optLong("size"),
            sent = o.optLong("sent"),
            sheets = o.optInt("pages") * (o.optJSONObject("settings")?.optInt("copies", 1) ?: 1),
            at = o.optLong("created_ms"),
        )
    }
}
