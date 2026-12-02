package org.aifore.stargrain

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray

// The extension popup's and desktop panel's colors (subscriber-client/native/apps/desktop/ui/panel.css).
val Bg = Color(0xFF0D1411)
val Panel = Color(0xFF16201B)
val TextColor = Color(0xFFE8F1EC)
val Muted = Color(0xFF8AA397)
val Accent = Color(0xFF4AE87A)
val Line = Color(0xFF23312A)
val Warn = Color(0xFFF0A030)

/** Grade colors, as in the popup: A/B green, C yellow, D amber, E orange, F red. */
fun gradeColor(code: String?): Color = when (code?.firstOrNull()) {
    'C' -> Color(0xFFE6CF2E)
    'D' -> Color(0xFFF0A030)
    'E' -> Color(0xFFF07A3A)
    'F' -> Color(0xFFF0564A)
    else -> Accent
}

@Composable
fun StargrainTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            background = Bg, surface = Panel, primary = Accent, onPrimary = Bg,
            onBackground = TextColor, onSurface = TextColor, outline = Line,
        ),
        content = content,
    )
}

@Composable
fun SectionTitle(text: String) {
    Text(text.uppercase(), color = Muted, fontSize = 11.sp, letterSpacing = 1.sp,
        modifier = Modifier.padding(bottom = 6.dp))
}

@Composable
fun Note(text: String, color: Color = Muted) {
    Text(text, color = color, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
}

/** Core display rows ({type: value|heading|sub|note}), rendered like the popup's markup. */
@Composable
fun Rows(rows: JSONArray) {
    Column {
        for (i in 0 until rows.length()) {
            val r = rows.getJSONObject(i)
            when (r.optString("type")) {
                "heading" -> Text(r.optString("text"), color = Muted, fontSize = 11.sp,
                    modifier = Modifier.padding(top = 8.dp, bottom = 2.dp))
                "note" -> Note(r.optString("text"))
                else -> Row(
                    Modifier.fillMaxWidth().padding(vertical = 2.dp,
                        horizontal = if (r.optString("type") == "sub") 10.dp else 0.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(r.optString("label"), color = Muted, fontSize = 13.sp)
                    Text(r.optString("value"), color = TextColor, fontSize = 13.sp,
                        textAlign = TextAlign.End)
                }
            }
        }
    }
}

/** Rows plus a "More detail" expander, like the popup. */
@Composable
fun RowsWithMore(rows: JSONArray, more: JSONArray?) {
    var open by remember { mutableStateOf(false) }
    Column {
        Rows(rows)
        if (more != null && more.length() > 0) {
            TextButton(onClick = { open = !open }, modifier = Modifier.padding(0.dp)) {
                Text(if (open) "▾ More detail" else "▸ More detail", color = Accent, fontSize = 12.sp)
            }
            if (open) Rows(more)
        }
    }
}
