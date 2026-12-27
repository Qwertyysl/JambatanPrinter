package app.jambatan

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.print.PrintJobInfo
import android.printservice.PrintService
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.IOException

/** Prints a file that was picked here or shared by another app. */
class PrintActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val shared = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            else -> emptyList()
        }
        // Another app must not make us read our own files.
        val files = shared.filter { it.scheme == "content" && it.authority?.startsWith(packageName) != true }
        setContent {
            AppTheme { PrintScreen(files, intent.getStringExtra(PRINTER), ::finish) }
        }
    }

    override fun onStart() {
        super.onStart()
        Core.visible.value++
    }

    override fun onStop() {
        Core.visible.value--
        super.onStop()
    }

    companion object {
        private const val PRINTER = "printer"

        fun open(context: Context, host: Host, printer: Printer) =
            context.startActivity(Intent(context, PrintActivity::class.java).putExtra(PRINTER, "${host.id}/${printer.id}"))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PrintScreen(shared: List<Uri>, wanted: String?, close: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val state by Core.state.collectAsStateWithLifecycle()
    val last = remember { context.getSharedPreferences("app", Context.MODE_PRIVATE) }
    var files by rememberSaveable { mutableStateOf(shared) }
    var key by rememberSaveable { mutableStateOf(wanted ?: last.getString("printer", null)) }
    val all = state.hosts.flatMap { h -> h.printers.map { h to it } }
    val chosen = all.find { (h, p) -> "${h.id}/${p.id}" == key } ?: all.firstOrNull()
    var edited by remember(chosen?.second?.id) { mutableStateOf<Settings?>(null) }
    var sending by remember { mutableStateOf(false) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { if (it.isNotEmpty()) files = it }

    fun fail(e: Exception) = Toast.makeText(context, e.message, Toast.LENGTH_LONG).show()

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.print)) },
                navigationIcon = { IconButton(close) { Icon(painterResource(R.drawable.back), stringResource(R.string.back)) } },
                actions = {
                    if (chosen != null) {
                        val (host, printer) = chosen
                        var menu by remember { mutableStateOf(false) }
                        IconButton({ menu = true }) { Icon(painterResource(R.drawable.more), stringResource(R.string.more)) }
                        DropdownMenu(menu, { menu = false }) {
                            DropdownMenuItem({ Text(stringResource(R.string.save_usual)) }, {
                                menu = false
                                scope.launch {
                                    // Copies and pages belong to one document.
                                    val usual = (edited ?: host.own[printer.id] ?: Settings()).copy(copies = 1, pages = "")
                                    val args = JSONObject().put("host_id", host.id).put("printer_id", printer.id).put("settings", usual.json())
                                    try {
                                        Core.call("client.defaults_set", args)
                                        Toast.makeText(context, R.string.saved, Toast.LENGTH_SHORT).show()
                                    } catch (e: Core.Failure) {
                                        fail(e)
                                    }
                                }
                            })
                            DropdownMenuItem({ Text(stringResource(R.string.all_as_server)) }, {
                                menu = false
                                edited = Settings()
                            })
                        }
                    }
                },
            )
        },
        bottomBar = {
            if (chosen != null) {
                val (host, printer) = chosen
                val settings = edited ?: host.own[printer.id] ?: Settings()
                Button(
                    {
                        sending = true
                        scope.launch {
                            try {
                                for (f in files) Send.uri(context, f, host.id, printer.id, settings)
                                last.edit().putString("printer", "${host.id}/${printer.id}").apply()
                                Toast.makeText(context, if (host.link == "online") R.string.sent else R.string.sent_later, Toast.LENGTH_LONG).show()
                                close()
                            } catch (e: Core.Failure) {
                                fail(e)
                            } catch (e: IOException) {
                                fail(e)
                            } catch (e: SecurityException) {
                                fail(e)
                            } finally {
                                sending = false
                            }
                        }
                    },
                    Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(16.dp),
                    enabled = files.isNotEmpty() && !sending && validPages(settings.pages),
                ) { Text(stringResource(R.string.print)) }
            }
        },
    ) { inner ->
        Column(Modifier.padding(inner).verticalScroll(rememberScrollState())) {
            ListItem(
                headlineContent = { Text(stringResource(R.string.file)) },
                supportingContent = {
                    Text(if (files.isEmpty()) stringResource(R.string.pick_file) else files.joinToString("\n") { Send.nameOf(context, it) })
                },
                modifier = Modifier.clickable { pick.launch(arrayOf("application/pdf", "image/*")) },
            )
            if (chosen == null) {
                if (state.ready) Text(stringResource(R.string.no_printer), Modifier.padding(16.dp), color = MaterialTheme.colorScheme.error)
                return@Column
            }
            val (host, printer) = chosen
            Pick(
                stringResource(R.string.printer),
                "${printer.name} (${host.name})",
                all.map { (h, p) -> Entry(p.name, h.id == host.id && p.id == printer.id, h.name) { key = "${h.id}/${p.id}" } },
            )
            val settings = edited ?: host.own[printer.id] ?: Settings()
            SettingsForm(printer.caps, liveCaps(host, printer, settings), settings, withDocument = true) { edited = it }
        }
    }
}

/** “More options” of Android's own print screen: all that the driver has. */
class MoreOptionsActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val job = IntentCompat.getParcelableExtra(intent, PrintService.EXTRA_PRINT_JOB_INFO, PrintJobInfo::class.java)
        val at = job?.printerId?.localId?.split("/")
        if (job == null || at?.size != 2) {
            finish()
            return
        }
        setContent {
            AppTheme { Options(at, job) }
        }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun Options(at: List<String>, job: PrintJobInfo) {
        val state by Core.state.collectAsStateWithLifecycle()
        val host = state.hosts.find { it.id == at[0] }
        val printer = host?.printers?.find { it.id == at[1] }
        var edited by remember { mutableStateOf(job.getAdvancedStringOption(SETTINGS)?.let { Settings.of(JSONObject(it)) }) }
        val settings = edited ?: host?.own?.get(at[1]) ?: Settings()
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(printer?.name.orEmpty()) },
                    navigationIcon = { IconButton(::finish) { Icon(painterResource(R.drawable.back), stringResource(R.string.back)) } },
                )
            },
            bottomBar = {
                Button(
                    {
                        val changed = PrintJobInfo.Builder(job)
                        changed.putAdvancedOption(SETTINGS, settings.json().toString())
                        if (host != null && printer != null) {
                            val attributes = Offer(printer.caps, host.own[printer.id] ?: Settings()).attributes(job.attributes, settings)
                            changed.setAttributes(attributes)
                            attributes.mediaSize?.let { changed.putAdvancedOption(PAPER, it.id) }
                        }
                        setResult(RESULT_OK, Intent().putExtra(PrintService.EXTRA_PRINT_JOB_INFO, changed.build()))
                        finish()
                    },
                    Modifier.fillMaxWidth().navigationBarsPadding().imePadding().padding(16.dp),
                ) { Text(stringResource(R.string.ok)) }
            },
        ) { inner ->
            Column(Modifier.padding(inner).verticalScroll(rememberScrollState())) {
                if (host != null && printer != null) {
                    // Copies and pages are chosen on Android's own screen.
                    SettingsForm(printer.caps, liveCaps(host, printer, settings), settings, withDocument = false) { edited = it }
                }
            }
        }
    }

    companion object {
        const val SETTINGS = "jambatan.settings"
        const val PAPER = "jambatan.paper"
    }
}
