package org.aifore.stargrain

import android.content.Intent
import android.os.Bundle
import android.service.quicksettings.TileService
import android.content.ComponentName
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.layout.FlowRow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/**
 * Receives text shared from another app. Shows what will be counted (characters in and out, and
 * which AI app), and records an Estimated event only when the user taps Record. The text itself is
 * never stored or sent.
 */
class ShareActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = if (intent?.action == Intent.ACTION_SEND) {
            intent.getStringExtra(Intent.EXTRA_TEXT).orEmpty()
        } else ""
        // The sending app, when Android says (android-app://<package>).
        val source = referrer?.takeIf { it.scheme == "android-app" }?.host
        val inspected = JSONObject(core.inspectShared(text, source))
        val apps = JSONArray(core.apps())
        setContent {
            StargrainTheme {
                ShareScreen(text, inspected, apps, onDone = { finish() })
            }
        }
    }
}

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun ShareScreen(text: String, inspected: JSONObject, apps: JSONArray, onDone: () -> Unit) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val scope = rememberCoroutineScope()
    var appId by remember { mutableStateOf(inspected.optString("app_id").takeIf { it.isNotEmpty() && it != "null" }) }
    var result by remember { mutableStateOf<JSONObject?>(null) }
    var busy by remember { mutableStateOf(false) }

    Column(Modifier.background(Bg).padding(20.dp)) {
        Text("Measure with Stargrain", color = Accent, fontWeight = FontWeight.SemiBold, fontSize = 17.sp)
        val error = inspected.optString("error").takeIf { it.isNotEmpty() }
        if (error != null) {
            Note(error, Warn)
            OutlinedButton(onClick = onDone, modifier = Modifier.padding(top = 14.dp)) { Text("Close", color = TextColor) }
            return@Column
        }
        val inChars = inspected.optLong("input_chars")
        val outChars = inspected.optLong("output_chars")
        Note("Your words: ${"%,d".format(inChars)} characters · AI reply: ${"%,d".format(outChars)} characters. Counted as estimated tokens; the text isn't stored or sent.")

        Text("Which AI app?", color = Muted, fontSize = 12.sp, modifier = Modifier.padding(top = 14.dp, bottom = 4.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            for (i in 0 until apps.length()) {
                val a = apps.getJSONObject(i)
                val id = a.getString("id")
                FilterChip(selected = appId == id, onClick = { appId = id },
                    label = { Text(a.getString("name")) })
            }
        }

        val r = result
        if (r != null) {
            if (r.optBoolean("ok")) {
                Note("Recorded: ${r.optString("code")}", Accent)
            } else {
                Note(r.optString("error"), Warn)
            }
        }

        Row(Modifier.fillMaxWidth().padding(top = 16.dp), horizontalArrangement = Arrangement.End) {
            OutlinedButton(onClick = onDone) { Text(if (r?.optBoolean("ok") == true) "Done" else "Cancel", color = TextColor) }
            if (r?.optBoolean("ok") != true) {
                Button(
                    enabled = appId != null && !busy,
                    modifier = Modifier.padding(start = 8.dp),
                    onClick = {
                        busy = true
                        scope.launch {
                            val out = withContext(Dispatchers.IO) {
                                JSONObject(ctx.core.recordShared(appId!!, text, null))
                            }
                            result = out
                            busy = false
                            TileService.requestListeningState(ctx, ComponentName(ctx, StargrainTileService::class.java))
                        }
                    },
                ) { Text(if (busy) "Recording…" else "Record") }
            }
        }
    }
}
