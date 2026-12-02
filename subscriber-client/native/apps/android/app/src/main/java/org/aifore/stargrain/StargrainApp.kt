package org.aifore.stargrain

import android.app.Application
import org.aifore.stargrain.core.Stargrain

/** Holds the one Rust core for this process (its state lives in the app's private files). */
class StargrainApp : Application() {
    val core: Stargrain by lazy { Stargrain(filesDir.path, "android") }
}

val android.content.Context.core: Stargrain
    get() = (applicationContext as StargrainApp).core
