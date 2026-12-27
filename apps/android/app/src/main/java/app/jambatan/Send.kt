package app.jambatan

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.util.UUID

/** Hands documents over to the core, which keeps them until they arrive. */
object Send {
    /** The user's usual settings must already be part of [settings]. */
    suspend fun file(context: Context, file: File, name: String, host: String, printer: String, settings: Settings): Job {
        val args = JSONObject()
            .put("host_id", host).put("printer_id", printer).put("path", file.path).put("doc_name", name)
            .put("settings", settings.json()).put("complete", true)
        val job = Core.ask("client.print", args, Job::of)
        Delivery.schedule(context)
        return job
    }

    suspend fun uri(context: Context, uri: Uri, host: String, printer: String, settings: Settings) {
        val file = temporary(context)
        try {
            try {
                withContext(Dispatchers.IO) { fetch(context, uri, file) }
            } catch (e: IOException) {
                throw IOException(context.getString(R.string.cannot_read), e)
            } catch (e: RuntimeException) { // whatever the other app throws, a missing permission included
                throw IOException(context.getString(R.string.cannot_read), e)
            }
            file(context, file, nameOf(context, uri), host, printer, settings)
        } finally {
            file.delete()
        }
    }

    fun temporary(context: Context): File = context.cacheDir.resolve("print").apply { mkdirs() }.resolve(UUID.randomUUID().toString())

    fun nameOf(context: Context, uri: Uri): String {
        val shown = try {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        } catch (_: RuntimeException) {
            null // the other app answers as it likes
        }
        return shown ?: uri.lastPathSegment.orEmpty()
    }

    private fun fetch(context: Context, uri: Uri, file: File) {
        val type = context.contentResolver.getType(uri).orEmpty()
        if (type.startsWith("image/") && type !in setOf("image/jpeg", "image/png")) {
            // Phones also take HEIC and WebP, which printers do not know.
            val picture = decode(context, uri) ?: throw IOException("not a picture")
            file.outputStream().use { picture.compress(Bitmap.CompressFormat.JPEG, 95, it) }
            return
        }
        val from = context.contentResolver.openInputStream(uri) ?: throw IOException("no data")
        from.use { i -> file.outputStream().use(i::copyTo) }
    }

    private fun decode(context: Context, uri: Uri): Bitmap? = if (Build.VERSION.SDK_INT >= 28) {
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(context.contentResolver, uri)) { d, _, _ -> d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE }
    } else {
        context.contentResolver.openInputStream(uri)?.use(BitmapFactory::decodeStream)
    }
}
