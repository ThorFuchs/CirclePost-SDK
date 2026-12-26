package org.circlepost.demo.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import org.circlepost.chat.CircleRecord

@Composable
fun CircleListScreen(state: AppState, open: (String) -> Unit) = Screen("Circle Chat", back = null, actions = {
    TextButton({ open("settings") }) { Text("Einstellungen") }
}) {
    Button({ open("new") }, Modifier.fillMaxWidth().testTag("new"), enabled = state.ready) { Text("Neuer Circle") }
    Button({ open("join") }, Modifier.fillMaxWidth().testTag("join"), enabled = state.ready) { Text("Beitreten") }
    if (state.peers > 0) Text("${state.peers} Gerät(e) im selben WLAN verbunden", style = MaterialTheme.typography.bodySmall)
    if (state.ready && state.records.isEmpty()) {
        Text("Noch keine Circles. Starte einen neuen Circle oder tritt mit QR-Code oder Code bei.", Modifier.padding(vertical = 24.dp))
    }
    LazyColumn {
        items(state.records, key = { it.formationId }) { record ->
            Column(Modifier.fillMaxWidth().testTag("circle-row").clickable { open("circle:${record.formationId}") }.padding(vertical = 12.dp)) {
                Text(record.title, style = MaterialTheme.typography.titleMedium)
                Text(subtitle(state, record), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            HorizontalDivider()
        }
    }
}

private fun subtitle(state: AppState, record: CircleRecord): String = when {
    record.closed -> "Geschlossen"
    record.stopped != null -> "Gestoppt (${record.stopped})"
    record.activated -> "Aktiv · du bist ${record.ownLabel ?: "?"}"
    else -> state.activation[record.formationId] ?: state.statuses[record.formationId]?.stage?.title ?: "Formation"
}

@Composable
fun NewCircleScreen(model: AppModel, back: () -> Unit) = Screen("Neuer Circle", back) {
    var own by remember { mutableStateOf("") }
    var others by remember { mutableStateOf(listOf("")) }
    Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(own, { own = it }, Modifier.fillMaxWidth().testTag("own-label"), label = { Text("Dein Name im Circle") }, singleLine = true)
        others.forEachIndexed { i, label ->
            OutlinedTextField(
                label, { new -> others = others.toMutableList().also { it[i] = new } }, Modifier.fillMaxWidth().testTag("other-$i"),
                label = { Text("Person ${i + 1}") }, singleLine = true,
            )
        }
        if (others.size < 7) TextButton({ others = others + "" }) { Text("Person hinzufügen") }
        Text(
            "Ein Circle hat 2 bis 8 Personen. Du paarst danach jede Person direkt, mit gegenseitig gescannten QR-Codes oder einem kurzen Code. Anbieter: ${model.deliveryOrigin}",
            style = MaterialTheme.typography.bodySmall,
        )
        Button(
            { model.createCircle(own.trim(), others.map(String::trim).filter(String::isNotEmpty), back) },
            Modifier.fillMaxWidth().testTag("create"), enabled = own.isNotBlank() && others.any(String::isNotBlank),
        ) { Text("Anlegen") }
    }
}

@Composable
fun SettingsScreen(model: AppModel, back: () -> Unit) = Screen("Einstellungen", back) {
    var origin by remember { mutableStateOf(model.deliveryOrigin) }
    var port by remember { mutableStateOf(model.loopbackPort.toString()) }
    var loopback by remember { mutableStateOf(model.usesLoopback) }
    val number = port.toIntOrNull()?.takeIf { it in 1..65535 }
    Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(origin, { origin = it }, Modifier.fillMaxWidth(), label = { Text("HTTPS-Origin") }, singleLine = true)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Server über das USB-Kabel (adb)", Modifier.weight(1f))
            Switch(loopback, { loopback = it }, Modifier.testTag("loopback"))
        }
        if (loopback) OutlinedTextField(
            port, { port = it }, Modifier.fillMaxWidth(), label = { Text("Loopback-Port") }, singleLine = true, isError = number == null,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        )
        Text(
            "Nur für die lokale Entwicklung: Neue Circles pinnen diese Origin. Mit dem Kabel gehen die Anfragen an 127.0.0.1 auf diesem Gerät, und `adb reverse tcp:8787 tcp:8787` leitet sie an den Anbieter auf dem Rechner. Sonst gehen sie über HTTPS an die Origin. Beides gilt nach dem Neustart der App.",
            style = MaterialTheme.typography.bodySmall,
        )
        Button({
            model.deliveryOrigin = origin.trim()
            model.usesLoopback = loopback
            number?.let { model.loopbackPort = it }
            back()
        }, enabled = number != null || !loopback) { Text("Speichern") }
    }
}
