package test.printing

import android.app.Activity
import android.graphics.Color
import android.graphics.Paint
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.PrintManager
import android.print.pdf.PrintedPdfDocument
import java.io.FileOutputStream

class Main : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) getSystemService(PrintManager::class.java).print("From an app", OnePage(), null)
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
            page.canvas.drawRect(50f, 50f, 200f, 200f, Paint().apply { color = Color.RED })
            pdf.finishPage(page)
            FileOutputStream(to.fileDescriptor).use(pdf::writeTo)
            pdf.close()
            callback.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
        }
    }
}
