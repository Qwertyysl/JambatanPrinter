package app.jambatan

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.json.JSONObject

/** Asks the driver which choices go together, a moment after each change. */
@Composable
fun liveCaps(host: Host, printer: Printer, settings: Settings): Caps {
    var live by remember(host.id, printer.id) { mutableStateOf(printer.caps) }
    LaunchedEffect(host.id, printer.id, settings) {
        delay(350)
        val args = JSONObject().put("host_id", host.id).put("printer_id", printer.id).put("settings", settings.json())
        try {
            live = Core.ask("client.options", args, Caps::of)
        } catch (_: Core.Failure) {
            // The last known choices stay.
        }
    }
    return live
}

/**
 * The printer's settings as its driver lists them. [own] tells what is set on
 * the computer, [live] what is possible with the choices made so far.
 */
@Composable
fun SettingsForm(own: Caps, live: Caps, settings: Settings, withDocument: Boolean, onChange: (Settings) -> Unit) {
    Column {
        if (live.presets.isNotEmpty()) {
            val none = stringResource(R.string.none)
            Pick(
                stringResource(R.string.preset),
                live.presets.find { it.first == settings.preset }?.second ?: none,
                listOf(Entry(none, settings.preset == null) { onChange(settings.copy(preset = null)) }) +
                    live.presets.map { (id, name) -> Entry(name, settings.preset == id) { onChange(settings.copy(preset = id)) } },
            )
        }
        if (withDocument) {
            Copies(settings, live.maxCopies, onChange)
            Pages(settings, onChange)
        }
        Paper(own, live, settings, onChange)
        Pick(
            stringResource(R.string.orientation),
            stringResource((ORIENTATIONS.find { it.first == settings.orientation } ?: ORIENTATIONS[0]).second),
            ORIENTATIONS.map { (id, name) -> Entry(stringResource(name), settings.orientation == id) { onChange(settings.copy(orientation = id)) } },
        )
        Pick(
            stringResource(R.string.scaling),
            stringResource((SCALINGS.find { it.first == settings.scaling } ?: SCALINGS[0]).second),
            SCALINGS.map { (id, name) -> Entry(stringResource(name), settings.scaling == id) { onChange(settings.copy(scaling = id)) } },
        )
        val sections = live.features.sortedBy { GROUPS.indexOfFirst { g -> g.first == it.group }.let { i -> if (i < 0) GROUPS.size else i } }
            .groupBy { it.section.ifEmpty { stringResource(GROUPS.find { g -> g.first == it.group }?.second ?: R.string.group_other) } }
        for ((name, features) in sections) {
            Heading(name)
            for (f in features) key(f.id) { FeatureRow(own.feature(f.id), f, settings, onChange) }
        }
    }
}

@Composable
fun Heading(text: String) {
    Text(
        text,
        Modifier.padding(start = 16.dp, top = 20.dp, end = 16.dp, bottom = 4.dp),
        color = MaterialTheme.colorScheme.primary,
        style = MaterialTheme.typography.titleSmall,
    )
}

/** One line of a list of choices. */
class Entry(val name: String, val on: Boolean, val note: String? = null, val pick: () -> Unit)

/** A setting that opens the list of its choices. */
@Composable
fun Pick(title: String, value: String, entries: List<Entry>) {
    var open by remember { mutableStateOf(false) }
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(value) },
        modifier = Modifier.clickable { open = true },
    )
    if (!open) return
    val list = rememberLazyListState(entries.indexOfFirst { it.on }.coerceAtLeast(0))
    AlertDialog(
        onDismissRequest = { open = false },
        title = { Text(title) },
        text = {
            LazyColumn(Modifier.heightIn(max = 420.dp), list) {
                itemsIndexed(entries) { _, e ->
                    Row(
                        Modifier.fillMaxWidth().clickable {
                            open = false
                            e.pick()
                        }.padding(vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(e.on, null, Modifier.padding(end = 16.dp))
                        Column {
                            Text(e.name, style = MaterialTheme.typography.bodyLarge)
                            if (e.note != null) Text(e.note, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton({ open = false }) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun Copies(settings: Settings, max: Int, onChange: (Settings) -> Unit) {
    ListItem(
        headlineContent = { Text(stringResource(R.string.copies)) },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                TextButton({ onChange(settings.copy(copies = settings.copies - 1)) }, enabled = settings.copies > 1) { Text("−") }
                Text("${settings.copies}", style = MaterialTheme.typography.titleMedium)
                TextButton({ onChange(settings.copy(copies = settings.copies + 1)) }, enabled = settings.copies < max) { Text("+") }
            }
        },
    )
}

@Composable
private fun Pages(settings: Settings, onChange: (Settings) -> Unit) {
    OutlinedTextField(
        settings.pages,
        { onChange(settings.copy(pages = it)) },
        Modifier.fillMaxWidth().padding(horizontal = 16.dp),
        label = { Text(stringResource(R.string.pages)) },
        placeholder = { Text(stringResource(R.string.pages_hint)) },
        isError = !validPages(settings.pages),
        singleLine = true,
    )
}

fun validPages(text: String) = text.isBlank() || text.split(",").all { part ->
    val m = Regex("""\s*(\d{0,5})\s*(-?)\s*(\d{0,5})\s*""").matchEntire(part) ?: return@all false
    val (a, dash, b) = m.destructured
    val from = a.toIntOrNull()
    val to = b.toIntOrNull()
    if (dash.isEmpty()) from != null && from > 0 && to == null else (from ?: 1) in 1..(to ?: Int.MAX_VALUE) && (from != null || to != null)
}

@Composable
private fun Paper(own: Caps, live: Caps, settings: Settings, onChange: (Settings) -> Unit) {
    var typing by remember { mutableStateOf(false) }
    val as_ = stringResource(R.string.as_server)
    val server = own.defaultMedia?.let { "$as_ (${own.named(it)?.name ?: millimetres(it)})" } ?: as_
    val chosen = settings.media
    val named = chosen?.let(live::named)
    val document = stringResource(R.string.paper_document)
    val clash = stringResource(R.string.clash)
    Pick(
        stringResource(R.string.paper),
        when {
            settings.mediaFromDocument -> document
            chosen == null -> server
            else -> named?.name ?: millimetres(chosen)
        },
        buildList {
            add(Entry(server, chosen == null && !settings.mediaFromDocument) { onChange(settings.copy(media = null, mediaFromDocument = false)) })
            add(Entry(document, settings.mediaFromDocument) { onChange(settings.copy(media = null, mediaFromDocument = true)) })
            if (live.custom != null) add(Entry(stringResource(R.string.paper_custom), chosen != null && named == null) { typing = true })
            for (m in live.media) {
                add(
                    Entry(m.name, named == m, millimetres(m.size) + if (m.blocked) " – $clash" else "") {
                        onChange(settings.copy(media = m.size, mediaFromDocument = false))
                    },
                )
            }
        },
    )
    if (typing && live.custom != null) {
        CustomPaper(chosen ?: own.defaultMedia ?: Size(80_000, 200_000), live.custom, { typing = false }) {
            typing = false
            onChange(settings.copy(media = it, mediaFromDocument = false))
        }
    }
}

@Composable
private fun CustomPaper(start: Size, range: CustomRange, close: () -> Unit, done: (Size) -> Unit) {
    fun plain(um: Int) = (um / 1000.0).toBigDecimal().stripTrailingZeros().toPlainString()
    var w by remember { mutableStateOf(plain(start.w)) }
    var h by remember { mutableStateOf(plain(start.h)) }
    fun um(s: String) = s.replace(',', '.').toDoubleOrNull()?.takeIf { it > 0 && it < 100_000 }?.let { Math.round(it * 1000).toInt() }
    val size = um(w)?.let { a -> um(h)?.let { b -> Size(a, b) } }
    val fits = size != null && range.accepts(size)
    AlertDialog(
        onDismissRequest = close,
        title = { Text(stringResource(R.string.paper_custom)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    for ((name, value, set) in listOf(Triple(R.string.width, w) { s: String -> w = s }, Triple(R.string.height, h) { s: String -> h = s })) {
                        OutlinedTextField(
                            value, set, Modifier.weight(1f),
                            label = { Text(stringResource(name)) },
                            suffix = { Text("mm") },
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                            isError = !fits, singleLine = true,
                        )
                    }
                }
                Text(
                    stringResource(R.string.paper_range, millimetres(range.minW), millimetres(range.maxW), millimetres(range.minH), millimetres(range.maxH)),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        },
        confirmButton = { TextButton({ if (size != null) done(size) }, enabled = fits) { Text(stringResource(R.string.ok)) } },
        dismissButton = { TextButton(close) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun FeatureRow(own: Feature?, f: Feature, settings: Settings, onChange: (Settings) -> Unit) {
    var typing by remember { mutableStateOf(false) }
    val as_ = stringResource(R.string.as_server)
    val server = own?.default?.let { "$as_ (${valueName(own, it)})" } ?: as_
    val now = settings.features[f.id]
    val typed = Typed.inside(now)
    val clash = stringResource(R.string.clash)
    Pick(
        featureName(f),
        if (now == null) server else valueName(f, now),
        buildList {
            add(Entry(server, now == null) { onChange(settings.with(f.id, null)) })
            for (o in f.options) add(Entry(optionName(f, o), now == o.id, clash.takeIf { o.blocked }) { onChange(settings.with(f.id, o.id)) })
            if (f.typed != null) add(Entry(stringResource(R.string.own_value), typed != null) { typing = true })
        },
    )
    if (typing && f.typed != null) {
        TypedValue(featureName(f), f.typed, typed.orEmpty(), { typing = false }) {
            typing = false
            onChange(settings.with(f.id, f.typed.prefix + it))
        }
    }
}

@Composable
private fun TypedValue(name: String, kind: Typed, start: String, close: () -> Unit, done: (String) -> Unit) {
    var text by remember { mutableStateOf(start) }
    val number = kind as? Typed.Number
    val secret = (kind as? Typed.Text)?.secret == true
    val digits = number != null || (kind as? Typed.Text)?.digits == true
    AlertDialog(
        onDismissRequest = close,
        title = { Text(name) },
        text = {
            OutlinedTextField(
                text, { text = it },
                supportingText = {
                    when (kind) {
                        is Typed.Number -> Text("${plain(kind.min)} – ${plain(kind.max)}")
                        is Typed.Text -> Text(stringResource(R.string.length, kind.min, kind.max))
                    }
                },
                suffix = { if (number != null && number.unit.isNotEmpty()) Text(number.unit) },
                visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
                keyboardOptions = KeyboardOptions(
                    keyboardType = when {
                        secret && digits -> KeyboardType.NumberPassword
                        secret -> KeyboardType.Password
                        digits -> KeyboardType.Decimal
                        else -> KeyboardType.Text
                    },
                ),
                isError = !kind.accepts(text.trim()), singleLine = true,
            )
        },
        confirmButton = { TextButton({ done(text.trim()) }, enabled = kind.accepts(text.trim())) { Text(stringResource(R.string.ok)) } },
        dismissButton = { TextButton(close) { Text(stringResource(R.string.cancel)) } },
    )
}

private fun plain(v: Double) = v.toBigDecimal().stripTrailingZeros().toPlainString()

@Composable
private fun featureName(f: Feature) = when (f.id) {
    "color" -> stringResource(R.string.group_color)
    "duplex" -> stringResource(R.string.duplex)
    "tray" -> stringResource(R.string.tray)
    "media-type" -> stringResource(R.string.media_type)
    "resolution" -> stringResource(R.string.resolution)
    "collate" -> stringResource(R.string.collate)
    else -> f.name.ifEmpty { f.id }
}

@Composable
private fun optionName(f: Feature, o: Choice) = when ("${f.id}=${o.id}") {
    "color=color" -> stringResource(R.string.color_on)
    "color=mono" -> stringResource(R.string.color_off)
    "duplex=one-sided" -> stringResource(R.string.one_sided)
    "duplex=long-edge" -> stringResource(R.string.long_edge)
    "duplex=short-edge" -> stringResource(R.string.short_edge)
    "collate=on" -> stringResource(R.string.yes)
    "collate=off" -> stringResource(R.string.no)
    else -> o.name.ifEmpty { o.id }
}

@Composable
private fun valueName(f: Feature, value: String): String {
    if (value.startsWith(Typed.SECRET)) return "••••"
    Typed.inside(value)?.let { return it }
    return f.options.find { it.id == value }?.let { optionName(f, it) } ?: value
}

private val ORIENTATIONS: List<Pair<String?, Int>> = listOf(null to R.string.orientation_document, "portrait" to R.string.portrait, "landscape" to R.string.landscape)

private val SCALINGS: List<Pair<String, Int>> = listOf("auto" to R.string.scale_auto, "actual" to R.string.scale_actual, "fit" to R.string.scale_fit, "fill" to R.string.scale_fill)

/** In the order in which they are shown. */
private val GROUPS: List<Pair<String, Int>> = listOf(
    "color" to R.string.group_color,
    "layout" to R.string.group_layout,
    "paper" to R.string.paper,
    "quality" to R.string.group_quality,
    "finishing" to R.string.group_finishing,
    "other" to R.string.group_other,
)
