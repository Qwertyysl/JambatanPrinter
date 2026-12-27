package app.jambatan

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.widget.Toast
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Checkbox
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import java.io.File
import kotlinx.coroutines.launch
import org.json.JSONObject

/** A newer version, and how much of it is here. */
data class Update(val newer: String?, val got: Long, val size: Long) {
    companion object {
        fun of(o: JSONObject) = Update(o.optString("newer").takeUnless { o.isNull("newer") }, o.optLong("got"), o.optLong("size"))
    }
}

private const val APK = "application/vnd.android.package-archive"

/** The core has checked the file; Android asks, and checks the signature too. */
private fun Context.install(path: String) {
    val uri = FileProvider.getUriForFile(this, "app.jambatan.files", File(path))
    startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, APK).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
}

/** Stands above every page while there is a newer version. */
@Composable
fun UpdateRow(update: Update) {
    val version = update.newer ?: return
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }

    fun load() {
        busy = true
        scope.launch {
            try {
                context.install(Core.ask("update.fetch") { it.getString("path") })
            } catch (e: Core.Failure) {
                Toast.makeText(context, e.message, Toast.LENGTH_LONG).show()
            } catch (e: ActivityNotFoundException) {
                Toast.makeText(context, e.message, Toast.LENGTH_LONG).show()
            }
            busy = false
        }
    }

    ListItem(
        headlineContent = { Text(stringResource(R.string.update_there, version)) },
        supportingContent = if (!busy) null else ({
            if (update.size > 0) {
                LinearProgressIndicator({ update.got.toFloat() / update.size }, Modifier.fillMaxWidth().padding(top = 8.dp))
            } else {
                LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 8.dp))
            }
        }),
        trailingContent = { if (!busy) TextButton(::load) { Text(stringResource(R.string.update)) } },
    )
}

/** The version in the settings, and whether to look for new ones. */
@Composable
fun VersionRows(daily: Boolean, act: (String, JSONObject) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var on by remember { mutableStateOf(daily) }
    var busy by remember { mutableStateOf(false) }
    val latest = stringResource(R.string.update_none)

    fun look() {
        busy = true
        scope.launch {
            try {
                if (Core.ask("update.check", read = Update::of).newer == null) Toast.makeText(context, latest, Toast.LENGTH_SHORT).show()
            } catch (e: Core.Failure) {
                Toast.makeText(context, e.message, Toast.LENGTH_LONG).show()
            }
            busy = false
        }
    }

    ListItem(
        headlineContent = { Text(stringResource(R.string.version, BuildConfig.VERSION_NAME)) },
        trailingContent = { TextButton(::look, enabled = !busy) { Text(stringResource(R.string.update_look)) } },
    )
    Row(
        Modifier.fillMaxWidth().toggleable(on) {
            on = it
            act("settings.set", JSONObject().put("check_updates", it))
        }.padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(on, null, Modifier.padding(end = 16.dp))
        Text(stringResource(R.string.update_daily))
    }
}
