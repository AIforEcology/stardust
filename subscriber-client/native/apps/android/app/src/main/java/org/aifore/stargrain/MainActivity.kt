package org.aifore.stargrain

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** The main screen: the desktop panel's content, in the same wording (all from the Rust core). */
class MainActivity : ComponentActivity() {
    private val refreshes = mutableIntStateOf(0)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { StargrainTheme { MainScreen(refreshes.intValue) } }
    }

    override fun onResume() {
        super.onResume()
        refreshes.intValue++ // e.g. after sharing a conversation
    }
}

@Composable
private fun MainScreen(refresh: Int) {
    val ctx = androidx.compose.ui.platform.LocalContext.current
    val scope = rememberCoroutineScope()
    var panel by remember { mutableStateOf<JSONObject?>(null) }
    var summary by remember { mutableStateOf<JSONObject?>(null) }
    var testing by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var coreField by remember { mutableStateOf("") }
    var tick by remember { mutableIntStateOf(0) }

    LaunchedEffect(refresh, tick) {
        withContext(Dispatchers.IO) {
            ctx.core.flush()
            val p = JSONObject(ctx.core.panel())
            val s = JSONObject(ctx.core.summary())
            withContext(Dispatchers.Main) {
                panel = p
                summary = s
                if (coreField.isEmpty()) coreField = p.optString("core").ifEmpty { p.optString("default_core") }
            }
        }
    }

    Column(
        Modifier.fillMaxSize().background(Bg).safeDrawingPadding().verticalScroll(rememberScrollState()),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(14.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("Stargrain  ", color = Accent, fontWeight = FontWeight.SemiBold, fontSize = 16.sp)
            Text("v${panel?.optString("version") ?: ""}", color = Muted, fontSize = 11.sp,
                modifier = Modifier.weight(1f))
            OutlinedButton(enabled = !testing, onClick = {
                testing = true
                scope.launch {
                    val r = withContext(Dispatchers.IO) { JSONObject(ctx.core.sendTest()) }
                    message = if (r.optBoolean("ok")) null else r.optString("error")
                    testing = false
                    tick++
                }
            }) { Text(if (testing) "Sending…" else "Test", color = TextColor) }
        }
        HorizontalDivider(color = Line)

        Section {
            SectionTitle("Last result")
            val last = panel?.optJSONObject("last")
            val code = last?.optString("code")
            Text(code ?: "–", color = gradeColor(code), fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold, fontSize = 28.sp)
            if (last != null) {
                Text(last.optString("sji"), color = Muted, fontFamily = FontFamily.Monospace, fontSize = 10.sp)
                RowsWithMore(last.getJSONArray("rows"), last.optJSONArray("more"))
            } else {
                Note("Nothing measured yet. Share a conversation from an AI app to Stargrain, or press Test.")
            }
            val err = message ?: panel?.optString("error")?.takeIf { it.isNotEmpty() && it != "null" }
            if (err != null) Note(err, Warn)
        }

        Section {
            SectionTitle("Your total")
            val s = summary
            when {
                s == null -> Note("Loading…")
                s.has("error") -> Note(s.optString("error"), Warn)
                else -> RowsWithMore(s.getJSONArray("rows"), s.optJSONArray("more"))
            }
        }

        Section {
            SectionTitle("How to measure")
            Note("In Claude, ChatGPT or Gemini, copy a reply or a conversation, then share the text to Stargrain (or use Share → Stargrain where the app shares text). Only the number of characters is used; the text stays on your phone.")
            Note("Add the Stargrain tile to Quick Settings to see your latest result at a glance.")
        }

        Section {
            SectionTitle("Stargrain Core")
            OutlinedTextField(
                value = coreField,
                onValueChange = { coreField = it },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = {
                    scope.launch {
                        message = withContext(Dispatchers.IO) {
                            try { ctx.core.setCore(coreField); null } catch (e: Exception) { e.message }
                        }
                        tick++
                    }
                }),
            )
            val waiting = panel?.optInt("outbox") ?: 0
            if (waiting > 0) Note("$waiting ${if (waiting == 1) "event is" else "events are"} waiting to be sent.")
        }

        Text("Open source · github.com/AIforEcology/stardust", color = Muted, fontSize = 11.sp,
            modifier = Modifier.padding(14.dp))
    }
}

@Composable
private fun Section(content: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp)) { content() }
    HorizontalDivider(color = Line)
}
