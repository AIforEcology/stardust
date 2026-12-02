package org.aifore.stargrain

import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import org.json.JSONObject

/** Quick Settings tile: the latest result's code (the extension's toolbar badge). Tap opens the app. */
class StargrainTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        val tile = qsTile ?: return
        val badge = runCatching { JSONObject(core.badge()) }.getOrNull()
        val text = badge?.optString("text")?.takeIf { it.isNotEmpty() }
        // The code goes in the label: compact Quick Settings rows show only the label.
        tile.label = text ?: "Stargrain"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            tile.subtitle = if (text != null) "Stargrain" else "No result yet"
        }
        tile.state = if (text != null) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.updateTile()
    }

    override fun onClick() {
        super.onClick()
        val intent = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(
                PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE),
            )
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }
}
