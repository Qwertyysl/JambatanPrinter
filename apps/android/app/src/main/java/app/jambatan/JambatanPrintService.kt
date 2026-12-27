package app.jambatan

import android.os.ParcelFileDescriptor
import android.print.PrintAttributes
import android.print.PrintAttributes.Margins
import android.print.PrintAttributes.MediaSize
import android.print.PrintAttributes.Resolution
import android.print.PrinterCapabilitiesInfo
import android.print.PrinterId
import android.print.PrinterInfo
import android.printservice.PrintJob
import android.printservice.PrintService
import android.printservice.PrinterDiscoverySession
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job as Coroutine
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.IOException

/** Puts the printers into the print screen of every Android app. */
class JambatanPrintService : PrintService() {
    override fun onCreatePrinterDiscoverySession(): PrinterDiscoverySession = Session()

    private inner class Session : PrinterDiscoverySession() {
        private var search: Coroutine? = null
        private val multicast = multicastLock()

        override fun onStartPrinterDiscovery(priorityList: MutableList<PrinterId>) {
            multicast.acquire()
            search?.cancel()
            search = Core.scope.launch {
                while (true) {
                    refresh()
                    delay(3000)
                }
            }
        }

        override fun onStopPrinterDiscovery() = onDestroy()

        override fun onStartPrinterStateTracking(printerId: PrinterId) {
            Core.scope.launch { refresh() }
        }

        override fun onStopPrinterStateTracking(printerId: PrinterId) = Unit

        override fun onValidatePrinters(printerIds: MutableList<PrinterId>) {
            Core.scope.launch { refresh() }
        }

        override fun onDestroy() {
            search?.cancel()
            if (multicast.isHeld) multicast.release()
        }

        private suspend fun refresh() {
            val hosts = try {
                Core.hosts()
            } catch (e: Core.Failure) {
                Log.w("jambatan", "printers: ${e.message}")
                return
            }
            if (isDestroyed) return
            val now = hosts.flatMap { h -> h.printers.map { p -> info(generatePrinterId("${h.id}/${p.id}"), h, p) } }
            val ids = now.map { it.id }.toSet()
            removePrinters(printers.map { it.id }.filter { it !in ids })
            addPrinters(now)
        }
    }

    private fun info(id: PrinterId, h: Host, p: Printer): PrinterInfo {
        val offer = Offer(p.caps, h.own[p.id] ?: Settings())
        // Jobs wait on the phone while the computer is away, so the printer
        // can always be chosen.
        return PrinterInfo.Builder(id, p.name.ifEmpty { getString(R.string.printer) }, PrinterInfo.STATUS_IDLE).setDescription(h.name).setCapabilities(offer.capabilities(id)).build()
    }

    override fun onPrintJobQueued(printJob: PrintJob) {
        val info = printJob.info
        val at = info.printerId?.localId?.split("/")
        val data = printJob.document.data
        if (at == null || at.size != 2 || data == null || !printJob.start()) {
            printJob.fail(getString(R.string.cannot_read))
            return
        }
        Core.scope.launch {
            val file = Send.temporary(this@JambatanPrintService)
            try {
                withContext(Dispatchers.IO) {
                    ParcelFileDescriptor.AutoCloseInputStream(data).use { i -> file.outputStream().use(i::copyTo) }
                }
                val chosen = printJob.getAdvancedStringOption(MoreOptionsActivity.SETTINGS)?.let { Settings.of(JSONObject(it)) }
                val host = Core.hosts().find { it.id == at[0] }
                val printer = host?.printers?.find { it.id == at[1] } ?: throw IOException(getString(R.string.not_shared))
                val own = host.own[printer.id] ?: Settings()
                val settings = Offer(printer.caps, own)
                    .changed(info.attributes, chosen ?: own, printJob.getAdvancedStringOption(MoreOptionsActivity.PAPER))
                    .copy(copies = info.copies)
                val job = Send.file(this@JambatanPrintService, file, info.label.toString(), host.id, printer.id, settings)
                printJob.setTag(job.id)
                follow(printJob, job.id)
            } catch (e: Core.Failure) {
                printJob.fail(e.message)
            } catch (e: IOException) {
                printJob.fail(e.message)
            } finally {
                file.delete()
            }
        }
    }

    /** Shows in Android's own list how far the job is. */
    private suspend fun follow(printJob: PrintJob, id: String) {
        while (!printJob.isCancelled) {
            val job = Core.jobs().find { it.id == id } ?: return
            when (job.state) {
                "done", "held" -> printJob.complete()
                "failed", "interrupted" -> printJob.fail(job.message)
                "cancelled" -> printJob.cancel()
                "waiting" -> if (printJob.isStarted) printJob.block(getString(R.string.state_waiting))
                else -> if (printJob.isBlocked) printJob.start()
            }
            if (job.over) return
            delay(1000)
        }
    }

    override fun onRequestCancelPrintJob(printJob: PrintJob) {
        printJob.cancel()
        val id = printJob.tag ?: return
        Core.scope.launch {
            try {
                Core.call("client.job_cancel", JSONObject().put("id", id))
            } catch (e: Core.Failure) {
                Log.w("jambatan", "cancel: ${e.message}")
            }
        }
    }
}

/** Translates between Android's print screen and the printer's driver. */
class Offer(private val caps: Caps, own: Settings) {
    private val paper = own.media ?: caps.defaultMedia ?: caps.media.firstOrNull()?.size ?: Size(210_000, 297_000, "A4")
    private val papers: List<Pair<MediaSize, Size>> = buildList {
        for (m in caps.media) if (none { it.second == m.size }) add(media(size, m.name, m.size) to m.size)
        if (caps.named(paper) == null) add(media(size, paper.name ?: millimetres(paper), paper) to paper)
    }
    private val paperDefault = listed(paper) ?: papers.last().first
    private val color = caps.feature("color")
    private val duplex = caps.feature("duplex")
    private val colorDefault = colorOf(own)
    private val sidesDefault = sidesOf(own)

    private fun listed(s: Size) = (caps.named(s)?.size ?: s).let { size -> papers.find { it.second == size }?.first }

    private fun colorOf(s: Settings) = COLORS[s.features["color"] ?: color?.default] ?: PrintAttributes.COLOR_MODE_COLOR

    private fun sidesOf(s: Settings) = SIDES[s.features["duplex"] ?: duplex?.default] ?: PrintAttributes.DUPLEX_MODE_NONE

    fun capabilities(id: PrinterId): PrinterCapabilitiesInfo = PrinterCapabilitiesInfo.Builder(id).apply {
        for ((m, _) in papers) addMediaSize(m, m === paperDefault)
        addResolution(Resolution("default", "600 dpi", 600, 600), true)
        setColorModes(color?.options.orEmpty().fold(colorDefault) { all, o -> all or (COLORS[o.id] ?: 0) }, colorDefault)
        setDuplexModes(duplex?.options.orEmpty().fold(sidesDefault or PrintAttributes.DUPLEX_MODE_NONE) { all, o -> all or (SIDES[o.id] ?: 0) }, sidesDefault)
        val (l, t, r, b) = caps.margins.map(::mils)
        setMinMargins(Margins(l, t, r, b))
    }.build()

    /** Shows [s] in Android's print screen, as far as it knows such things. */
    fun attributes(now: PrintAttributes, s: Settings): PrintAttributes = PrintAttributes.Builder().apply {
        (s.media?.let(::listed) ?: if (s.media == null && !s.mediaFromDocument) paperDefault else now.mediaSize)?.let(::setMediaSize)
        now.resolution?.let(::setResolution)
        now.minMargins?.let(::setMinMargins)
        setColorMode(colorOf(s))
        setDuplexMode(sidesOf(s))
    }.build()

    /**
     * Adds to [base] what was changed in Android's print screen. What stayed
     * as it was is not sent, so that the computer's own settings count.
     *
     * @param shown the paper which that screen showed for [base]
     */
    fun changed(a: PrintAttributes, base: Settings, shown: String?): Settings {
        var s = base
        val picked = a.mediaSize?.id
        if (picked != null && picked != (shown ?: paperDefault.id)) {
            papers.find { it.first.id == picked }?.let { s = s.copy(media = it.second, mediaFromDocument = false) }
        }
        if (color != null && a.colorMode != 0 && a.colorMode != colorOf(base)) {
            s = s.with("color", COLORS.entries.first { it.value == a.colorMode }.key)
        }
        if (duplex != null && a.duplexMode != 0 && a.duplexMode != sidesOf(base)) {
            s = s.with("duplex", SIDES.entries.first { it.value == a.duplexMode }.key)
        }
        return s
    }

    private companion object {
        val COLORS = mapOf("color" to PrintAttributes.COLOR_MODE_COLOR, "mono" to PrintAttributes.COLOR_MODE_MONOCHROME)
        val SIDES = mapOf(
            "one-sided" to PrintAttributes.DUPLEX_MODE_NONE,
            "long-edge" to PrintAttributes.DUPLEX_MODE_LONG_EDGE,
            "short-edge" to PrintAttributes.DUPLEX_MODE_SHORT_EDGE,
        )

        fun mils(um: Int) = Math.round(um / 25.4f)

        fun media(n: Int, name: String, s: Size) = MediaSize("p$n", name.ifEmpty { millimetres(s) }, mils(s.w).coerceAtLeast(1), mils(s.h).coerceAtLeast(1))
    }
}

fun millimetres(um: Int): String = java.text.DecimalFormat("0.#").format(um / 1000.0)

fun millimetres(s: Size) = "${millimetres(s.w)} × ${millimetres(s.h)} mm"
