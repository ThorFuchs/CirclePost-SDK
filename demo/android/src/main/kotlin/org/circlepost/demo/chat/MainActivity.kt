// Circle Chat: the demo chat for Android (S17d). Local development only: it
// talks to a provider on this device's loopback; no conformance claim.
package org.circlepost.demo.chat

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay

class MainActivity : ComponentActivity() {
    private val model: AppModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) { CircleChatApp(model) }
        }
    }
}

/** The one screen on top of the list: `new`, `join`, `settings`, `circle:<FormationID>` or `pair:<FormationID>:<slotID>`. */
@Composable
fun CircleChatApp(model: AppModel) {
    val state by model.state.collectAsStateWithLifecycle()
    var route by rememberSaveable { mutableStateOf("") }
    val parts = route.split(':')
    val record = parts.getOrNull(1)?.let { id -> state.records.firstOrNull { it.formationId == id } }
    val back = {
        if (parts[0] == "join") model.cancelCodeEntry()
        route = if (parts[0] == "pair") "circle:${parts[1]}" else ""
    }
    BackHandler(enabled = route.isNotEmpty(), onBack = back)

    // The core has no callback for time: deadlines show up on a look.
    LaunchedEffect(Unit) {
        while (true) {
            model.reload()
            delay(2000)
        }
    }

    when {
        route == "new" -> NewCircleScreen(model, back)
        route == "join" -> JoinScreen(model, state, back) { route = "circle:$it" }
        route == "settings" -> SettingsScreen(model, back)
        parts[0] == "circle" && record != null ->
            if (record.activated) ChatScreen(model, record, back) else FormationScreen(model, state, record, back) { route = "pair:${record.formationId}:$it" }
        parts[0] == "pair" && record != null -> PairSlotScreen(model, state, record, parts[2], back)
        else -> CircleListScreen(state) { route = it }
    }

    state.error?.let { message ->
        AlertDialog(
            onDismissRequest = model::errorSeen, title = { Text("Fehler") }, text = { Text(message) },
            confirmButton = { TextButton(model::errorSeen) { Text("OK") } },
        )
    }
}

/** A screen with a title and a way back. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Screen(title: String, back: (() -> Unit)?, actions: @Composable () -> Unit = {}, content: @Composable ColumnScope.() -> Unit) {
    Scaffold(
        modifier = Modifier.imePadding(),
        topBar = {
            TopAppBar(
                title = { Text(title, maxLines = 1) },
                navigationIcon = { if (back != null) TextButton(back) { Text("Zurück") } },
                actions = { actions() },
            )
        },
    ) { insets -> Column(Modifier.padding(insets).padding(horizontal = 16.dp).fillMaxWidth(), content = content) }
}

/** Asks before a step that cannot be undone. */
@Composable
fun Confirm(title: String, text: String, action: String, dismiss: () -> Unit, confirm: () -> Unit) {
    AlertDialog(
        onDismissRequest = dismiss, title = { Text(title) }, text = { Text(text) },
        confirmButton = {
            TextButton({
                dismiss()
                confirm()
            }) { Text(action, color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(dismiss) { Text("Nein") } },
    )
}
