package app.jambatan

import android.Manifest
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.provider.Settings as System
import android.text.format.DateUtils
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun AppTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val context = LocalContext.current
    val colors = when {
        Build.VERSION.SDK_INT >= 31 && dark -> dynamicDarkColorScheme(context)
        Build.VERSION.SDK_INT >= 31 -> dynamicLightColorScheme(context)
        dark -> darkColorScheme(primary = Color(0xFF7FD4D4), onPrimary = Color(0xFF003738))
        else -> lightColorScheme(primary = Color(0xFF0D6E73))
    }
    MaterialTheme(colors, content = content)
}

class MainActivity : ComponentActivity() {
    private val page = mutableIntStateOf(0)

    /** A link that another app opened. It counts only after a yes. */
    private val invitation = mutableStateOf<String?>(null)
    private val multicast by lazy { multicastLock() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) read(intent)
        setContent {
            AppTheme { Main(page.intValue, { page.intValue = it }, invitation.value) { invitation.value = null } }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        read(intent)
    }

    private fun read(intent: Intent) {
        page.intValue = intent.getIntExtra(PAGE, page.intValue)
        intent.data?.takeIf { it.scheme == "jambatan" }?.let { invitation.value = it.toString() }
    }

    override fun onStart() {
        super.onStart()
        Core.visible.value++
        multicast.acquire()
    }

    override fun onStop() {
        multicast.release()
        Core.visible.value--
        super.onStop()
    }

    companion object {
        const val PAGE = "page"
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Main(page: Int, go: (Int) -> Unit, invitation: String?, answered: () -> Unit) {
    val state by Core.state.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    fun act(method: String, args: JSONObject) {
        scope.launch {
            try {
                Core.call(method, args)
            } catch (e: Core.Failure) {
                Toast.makeText(context, e.message, Toast.LENGTH_LONG).show()
            }
        }
    }

    fun pair(target: String) = act("client.pair", JSONObject().put("target", target))

    val notify = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(state.hosts.isNotEmpty()) {
        // Asked when there is something to tell about, not on first sight.
        if (state.hosts.isNotEmpty() && Build.VERSION.SDK_INT >= 33) notify.launch(Manifest.permission.POST_NOTIFICATIONS)
    }
    val scan = rememberLauncherForActivityResult(ScanContract()) { r -> r.contents?.let(::pair) }
    val prompt = stringResource(R.string.scan_prompt)
    val scanNow = { scan.launch(ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setBeepEnabled(false).setOrientationLocked(false).setPrompt(prompt)) }

    if (invitation != null) {
        AlertDialog(
            onDismissRequest = answered,
            title = { Text(stringResource(R.string.connect_question)) },
            text = { Text(stringResource(R.string.connect_warning)) },
            confirmButton = {
                TextButton({
                    pair(invitation)
                    answered()
                }) { Text(stringResource(R.string.connect)) }
            },
            dismissButton = { TextButton(answered) { Text(stringResource(R.string.cancel)) } },
        )
    }

    val pages = listOf(R.string.printers to R.drawable.print, R.string.jobs to R.drawable.jobs, R.string.settings to R.drawable.settings)
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(pages[page].first)) },
                actions = {
                    if (page == 0 && state.hosts.isNotEmpty()) {
                        IconButton(scanNow) { Icon(painterResource(R.drawable.qr), stringResource(R.string.scan)) }
                    }
                },
            )
        },
        bottomBar = {
            NavigationBar {
                pages.forEachIndexed { i, (name, icon) ->
                    NavigationBarItem(page == i, { go(i) }, { Icon(painterResource(icon), null) }, label = { Text(stringResource(name)) })
                }
            }
        },
    ) { inner ->
        state.error?.let { Text(it, Modifier.padding(inner).padding(16.dp), color = MaterialTheme.colorScheme.error) }
        if (!state.ready) return@Scaffold
        when (page) {
            0 -> Printers(state, inner, scanNow, ::pair, ::act)
            1 -> Jobs(state.jobs, inner, ::act)
            else -> SettingsPage(inner, ::act)
        }
    }
}

@Composable
private fun Printers(state: Snapshot, inner: PaddingValues, scan: () -> Unit, pair: (String) -> Unit, act: (String, JSONObject) -> Unit) {
    val context = LocalContext.current
    val nearby = state.nearby.filter { !it.known }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = inner) {
        if (state.hosts.isEmpty()) {
            item {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(stringResource(R.string.first_steps))
                    Button(scan) { Text(stringResource(R.string.scan)) }
                }
            }
        }
        for (h in state.hosts) {
            item(h.id) { HostRow(h, pair, act) }
            items(h.printers, { "${h.id}/${it.id}" }) { p ->
                ListItem(
                    headlineContent = { Text(p.name) },
                    supportingContent = if (h.link == "online") ({ Text(stringResource(printerState(p.state))) }) else null,
                    leadingContent = { Icon(painterResource(R.drawable.print), null) },
                    modifier = Modifier.clickable { PrintActivity.open(context, h, p) },
                )
            }
        }
        if (nearby.isNotEmpty()) {
            item { Heading(stringResource(R.string.nearby)) }
            items(nearby, { it.id }) { n ->
                ListItem(
                    headlineContent = { Text(n.name.ifEmpty { stringResource(R.string.computer) }) },
                    trailingContent = { TextButton({ pair(n.id) }) { Text(stringResource(R.string.connect)) } },
                )
            }
        }
        item { PasteLink(pair) }
    }
}

@Composable
private fun HostRow(h: Host, pair: (String) -> Unit, act: (String, JSONObject) -> Unit) {
    var menu by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(h.name.ifEmpty { stringResource(R.string.computer) }, color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.titleMedium)
            Text(stringResource(linkState(h)), style = MaterialTheme.typography.bodySmall)
        }
        if (h.link == "denied" || h.link == "removed") TextButton({ pair(h.id) }) { Text(stringResource(R.string.ask_again)) }
        IconButton({ menu = true }) { Icon(painterResource(R.drawable.more), stringResource(R.string.more)) }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text(stringResource(R.string.remove)) }, {
                menu = false
                removing = true
            })
        }
    }
    if (removing) {
        AlertDialog(
            onDismissRequest = { removing = false },
            text = { Text(stringResource(R.string.remove_question, h.name)) },
            confirmButton = {
                TextButton({
                    removing = false
                    act("client.remove_host", JSONObject().put("id", h.id))
                }) { Text(stringResource(R.string.remove)) }
            },
            dismissButton = { TextButton({ removing = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@Composable
private fun PasteLink(pair: (String) -> Unit) {
    var text by rememberSaveable { mutableStateOf("") }
    Column(Modifier.padding(16.dp)) {
        OutlinedTextField(
            text, { text = it }, Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.paste_link)) },
            trailingIcon = {
                if (text.isNotBlank()) {
                    TextButton({
                        pair(text.trim())
                        text = ""
                    }) { Text(stringResource(R.string.connect)) }
                }
            },
            singleLine = true,
        )
    }
}

@Composable
private fun Jobs(jobs: List<Job>, inner: PaddingValues, act: (String, JSONObject) -> Unit) {
    if (jobs.isEmpty()) {
        Text(stringResource(R.string.no_jobs), Modifier.padding(inner).padding(16.dp))
        return
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = inner) {
        items(jobs, { it.id }) { j ->
            val id = JSONObject().put("id", j.id)
            ListItem(
                headlineContent = { Text(j.name) },
                overlineContent = { Text(j.printer) },
                supportingContent = {
                    Column {
                        val progress = if (j.state == "sending" && j.size > 0) " ${j.sent * 100 / j.size} %" else ""
                        val recent = java.lang.System.currentTimeMillis() - j.at < DateUtils.MINUTE_IN_MILLIS
                        val at = if (recent) stringResource(R.string.just_now) else DateUtils.getRelativeTimeSpanString(j.at)
                        Text(stringResource(stateText(j.state)) + progress + " · " + at)
                        if (j.pin != null && j.state == "held") Text("PIN: ${j.pin}", style = MaterialTheme.typography.titleMedium)
                        if (j.message.isNotEmpty()) Text(j.message)
                        if (j.warnings.isNotEmpty()) Text(stringResource(R.string.not_accepted, j.warnings.joinToString("; ")))
                        Row {
                            if (j.state == "failed" || j.state == "interrupted") TextButton({ act("client.job_retry", id) }) { Text(stringResource(R.string.again)) }
                            if (j.state == "held") TextButton({ act("client.job_release", id) }) { Text(stringResource(R.string.release)) }
                            if (j.over && j.state != "held") {
                                TextButton({ act("client.job_discard", id) }) { Text(stringResource(R.string.clear)) }
                            } else {
                                TextButton({ act("client.job_cancel", id) }) { Text(stringResource(R.string.cancel)) }
                            }
                        }
                    }
                },
            )
            HorizontalDivider()
        }
    }
}

@Composable
private fun SettingsPage(inner: PaddingValues, act: (String, JSONObject) -> Unit) {
    val context = LocalContext.current
    var config by remember { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(Unit) {
        try {
            config = Core.ask("settings.get") { it }
        } catch (e: Core.Failure) {
            Toast.makeText(context, e.message, Toast.LENGTH_LONG).show()
        }
    }
    val now = config ?: return
    var name by rememberSaveable { mutableStateOf(now.optString("device_name")) }
    var internet by rememberSaveable { mutableStateOf(now.optString("internet")) }
    var url by rememberSaveable { mutableStateOf(now.optString("relay_url")) }
    var token by rememberSaveable { mutableStateOf(now.optString("relay_token")) }
    Column(Modifier.padding(inner).verticalScroll(rememberScrollState())) {
        OutlinedTextField(
            name, { name = it }, Modifier.fillMaxWidth().padding(16.dp),
            label = { Text(stringResource(R.string.phone_name)) },
            trailingIcon = { TextButton({ act("settings.set", JSONObject().put("device_name", name)) }) { Text(stringResource(R.string.save)) } },
            singleLine = true,
        )
        Heading(stringResource(R.string.other_networks))
        for ((id, text) in listOf("public" to R.string.net_public, "own" to R.string.net_own, "off" to R.string.net_off)) {
            Row(
                Modifier.fillMaxWidth().selectable(internet == id) {
                    internet = id
                    if (id != "own") act("settings.set", JSONObject().put("internet", id))
                }.padding(horizontal = 16.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(internet == id, null, Modifier.padding(end = 16.dp))
                Text(stringResource(text))
            }
        }
        if (internet == "own") {
            Column(Modifier.padding(horizontal = 16.dp)) {
                OutlinedTextField(url, { url = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.net_address)) }, singleLine = true)
                OutlinedTextField(token, { token = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.net_token)) }, singleLine = true)
                TextButton({ act("settings.set", JSONObject().put("internet", "own").put("relay_url", url.trim()).put("relay_token", token.trim())) }) {
                    Text(stringResource(R.string.save))
                }
            }
        }
        HorizontalDivider(Modifier.padding(vertical = 8.dp))
        ListItem(
            headlineContent = { Text(stringResource(R.string.print_service)) },
            supportingContent = { Text(stringResource(R.string.print_service_about)) },
            modifier = Modifier.clickable { context.startActivity(Intent(System.ACTION_PRINT_SETTINGS)) },
        )
        Text(
            stringResource(R.string.version, BuildConfig.VERSION_NAME),
            Modifier.padding(16.dp),
            style = MaterialTheme.typography.bodySmall,
        )
    }
}

private fun linkState(h: Host) = when (h.link) {
    "online" -> if (h.via == "local") R.string.link_local else if (h.via == "relay") R.string.link_relay else R.string.link_direct
    "connecting" -> R.string.link_connecting
    "approval" -> R.string.link_approval
    "denied" -> R.string.link_denied
    "removed" -> R.string.link_removed
    else -> R.string.link_offline
}

private fun printerState(s: String) = when (s) {
    "ready" -> R.string.printer_ready
    "printing" -> R.string.state_printing
    "offline" -> R.string.printer_offline
    "paper-out" -> R.string.printer_paper_out
    "paper-jam" -> R.string.printer_paper_jam
    "paused" -> R.string.printer_paused
    "attention" -> R.string.printer_attention
    else -> R.string.printer_unknown
}
