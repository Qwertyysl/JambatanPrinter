package test.printing

import android.app.Activity
import android.content.ContentValues
import android.content.Intent
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.pdf.PdfDocument
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.PrintManager
import android.print.pdf.PrintedPdfDocument
import android.provider.MediaStore
import java.io.FileOutputStream

class Main : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState != null) return
        val name = intent.getStringExtra("share")
        if (name != null) share(name) else getSystemService(PrintManager::class.java).print("From an app", OnePage(), null)
    }

    /** Shares a new PDF, as a file manager does. */
    private fun share(name: String) {
        val row = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name)
            put(MediaStore.MediaColumns.MIME_TYPE, "application/pdf")
        }
        val uri = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, row)!!
        val pdf = PdfDocument()
        val page = pdf.startPage(PdfDocument.PageInfo.Builder(595, 842, 1).create())
        page.canvas.drawRect(72f, 72f, 144f, 144f, Paint().apply { color = Color.BLUE })
        pdf.finishPage(page)
        contentResolver.openOutputStream(uri)!!.use(pdf::writeTo)
        pdf.close()
        startActivity(
            Intent(Intent.ACTION_SEND).setType("application/pdf").setClassName("app.jambatan", "app.jambatan.PrintActivity")
                .putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
        )
        finish()
    }

    /** Something to look at in a picture. */
    private fun letter(c: Canvas) {
        val p = Paint(Paint.ANTI_ALIAS_FLAG)
        fun line(y: Float, size: Float, left: String, right: String = "") {
            p.textSize = size
            c.drawText(left, 60f, y, p)
            c.drawText(right, c.width - 60f - p.measureText(right), y, p)
        }
        line(90f, 28f, "Invois")
        line(118f, 12f, "Kedai Contoh", "No. 001")
        c.drawLine(60f, 140f, c.width - 60f, 140f, p)
        line(175f, 14f, "Kertas A4, 5 rim", "RM 75.00")
        line(205f, 14f, "Dakwat hitam, 2 botol", "RM 58.00")
        line(235f, 14f, "Sampul surat, 100 keping", "RM 22.00")
        c.drawLine(60f, 255f, c.width - 60f, 255f, p)
        line(285f, 16f, "Jumlah", "RM 155.00")
    }

    private inner class OnePage : PrintDocumentAdapter() {
        private lateinit var attributes: PrintAttributes

        override fun onLayout(old: PrintAttributes?, new: PrintAttributes, cancel: CancellationSignal, callback: LayoutResultCallback, extras: Bundle?) {
            attributes = new
            callback.onLayoutFinished(PrintDocumentInfo.Builder("From an app").setPageCount(1).build(), old != new)
        }

        override fun onWrite(pages: Array<PageRange>, to: ParcelFileDescriptor, cancel: CancellationSignal, callback: WriteResultCallback) {
            val pdf = PrintedPdfDocument(this@Main, attributes)
            val page = pdf.startPage(0)
            if (intent.getBooleanExtra("letter", false)) letter(page.canvas)
            else page.canvas.drawRect(50f, 50f, 200f, 200f, Paint().apply { color = Color.RED })
            pdf.finishPage(page)
            FileOutputStream(to.fileDescriptor).use(pdf::writeTo)
            pdf.close()
            callback.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
        }
    }
}
