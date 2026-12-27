package app.jambatan

import android.content.Context

/** The Rust side; see `apps/android/native`. */
object Native {
    init {
        System.loadLibrary("jambatan")
    }

    external fun start(context: Context, dir: String, name: String): String

    external fun call(method: String, args: String): String
}
