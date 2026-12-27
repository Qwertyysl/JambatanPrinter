package app.jambatan

import android.app.Application
import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.os.Build
import android.provider.Settings.Global
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        instance = this
    }

    companion object {
        lateinit var instance: App
            private set
    }
}

/** What the core knows right now. */
data class Snapshot(
    val hosts: List<Host> = emptyList(),
    val nearby: List<Nearby> = emptyList(),
    val jobs: List<Job> = emptyList(),
    val update: Update = Update(null, 0, 0),
    val error: String? = null,
    val ready: Boolean = false,
)

object Core {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val lock = Any()
    private var started = false

    /** Set while a window is open, so that it needs no notifications. */
    val visible = MutableStateFlow(0)

    /** Follows the core while somebody is looking. */
    val state = flow {
        var rev = Long.MAX_VALUE
        while (true) {
            try {
                val args = JSONObject().put("since", rev).put("timeout_ms", if (rev == Long.MAX_VALUE) 0 else 20_000)
                rev = ask("events.poll", args) { it.getLong("rev") }
                emit(snapshot())
                delay(150)
            } catch (e: Failure) {
                emit(Snapshot(error = e.message))
                delay(3000)
            }
        }
    }.stateIn(scope, SharingStarted.WhileSubscribed(5000), Snapshot())

    class Failure(message: String) : Exception(message)

    suspend fun call(method: String, args: JSONObject? = null): Any? = withContext(Dispatchers.IO) {
        start()
        unwrap(Native.call(method, args?.toString() ?: "null"))
    }

    suspend fun <T> ask(method: String, args: JSONObject? = null, read: (JSONObject) -> T): T = read(method) { read(call(method, args) as JSONObject) }

    private suspend fun <T> list(method: String, one: (JSONObject) -> T): List<T> = read(method) { (call(method) as JSONArray).objects().map(one) }

    private inline fun <T> read(method: String, body: () -> T): T = try {
        body()
    } catch (e: JSONException) {
        throw Failure("$method: ${e.message}")
    } catch (e: ClassCastException) {
        throw Failure("$method: ${e.message}")
    }

    suspend fun hosts() = list("client.hosts", Host::of)

    suspend fun jobs() = list("client.jobs", Job::of)

    private suspend fun snapshot() = Snapshot(
        hosts = hosts(),
        nearby = list("client.nearby", Nearby::of),
        jobs = jobs(),
        update = ask("update.state", read = Update::of),
        ready = true,
    )

    private fun unwrap(text: String): Any? {
        val o = JSONObject(text)
        if (o.has("error")) throw Failure(o.getString("error"))
        return o.opt("ok").takeIf { it != JSONObject.NULL }
    }

    private fun start() = synchronized(lock) {
        if (started) return@synchronized
        val app = App.instance
        val name = Global.getString(app.contentResolver, Global.DEVICE_NAME) ?: Build.MODEL
        unwrap(Native.start(app, app.filesDir.resolve("core").path, name))
        started = true
        app.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(NetworkWatch)
    }

    /** Tells the core at once when Wi-Fi and mobile data take turns. */
    private object NetworkWatch : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = changed()

        override fun onLost(network: Network) = changed()

        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) = changed()

        private fun changed() {
            scope.launch {
                try {
                    call("net.changed")
                } catch (e: Failure) {
                    Log.w("jambatan", "network change: ${e.message}")
                }
            }
        }
    }
}

/** Finding computers on the same Wi-Fi works only while this is held. */
fun Context.multicastLock() =
    applicationContext.getSystemService(android.net.wifi.WifiManager::class.java).createMulticastLock("jambatan").apply { setReferenceCounted(false) }
