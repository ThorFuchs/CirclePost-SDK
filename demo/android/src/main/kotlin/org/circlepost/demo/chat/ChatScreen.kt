package org.circlepost.demo.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.circlepost.CircleSessionException
import org.circlepost.LeaveOutcome
import org.circlepost.chat.ChatMessage
import org.circlepost.chat.ChatPayload
import org.circlepost.chat.ChatState
import org.circlepost.chat.CircleChat
import org.circlepost.chat.CircleRecord

/** [failure]: the last refresh failed; the next one tries again. */
data class ChatScreenState(val messages: List<ChatMessage> = emptyList(), val chat: ChatState? = null, val failure: String? = null)

/** One open chat. A send or a Leave goes on when the screen closes. */
class ChatModel(private val app: AppModel, private val formationId: String) : ViewModel() {
    private val mutable = MutableStateFlow(ChatScreenState())
    val state: StateFlow<ChatScreenState> = mutable

    fun refresh() = run(quiet = true) { chat ->
        val state = chat.refresh()
        mutable.update { it.copy(chat = state, failure = null) }
        if (state.closed) app.markClosed(formationId)
    }

    fun send(text: String) = run { it.send(text) }

    fun leave() = run { chat ->
        if (chat.leave() is LeaveOutcome.Pending) app.fail("Austritt noch nicht bestätigt. Bitte erneut versuchen.") else app.markClosed(formationId)
    }

    private fun run(quiet: Boolean = false, body: suspend (CircleChat) -> Unit) = viewModelScope.launch(Dispatchers.IO) {
        try {
            val chat = app.chat(formationId) ?: return@launch // The device is still opening.
            try {
                body(chat)
            } finally {
                mutable.update { it.copy(messages = chat.messages(), chat = chat.state()) }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (quiet) mutable.update { it.copy(failure = text(e)) } else app.fail(text(e))
        }
    }

    private fun text(error: Exception) = when (error) {
        is CircleSessionException.Closed -> "Der Circle ist geschlossen."
        is CircleSessionException.Leaving -> "Austritt läuft."
        is CircleSessionException.Blocked -> "Blockiert: ${error.reason}"
        is CircleSessionException.PendingRecord -> "Eine frühere Nachricht ist noch nicht bestätigt."
        is ChatPayload.InvalidText.TooLong -> "Die Nachricht ist zu lang."
        else -> describe(error)
    }
}

@Composable
fun ChatScreen(app: AppModel, record: CircleRecord, back: () -> Unit) {
    val model = viewModel(key = record.formationId) { ChatModel(app, record.formationId) }
    val state by model.state.collectAsStateWithLifecycle()
    var draft by rememberSaveable { mutableStateOf("") }
    var confirmLeave by rememberSaveable { mutableStateOf(false) }
    val closed = record.closed || state.chat?.closed == true
    // Messages without a place in the Circle's order come last.
    val sorted = state.messages.sortedBy { it.sequence ?: ULong.MAX_VALUE }

    LaunchedEffect(record.formationId) {
        while (true) {
            model.refresh().join()
            delay(2000)
        }
    }

    Screen(record.title, back, actions = { if (!closed) TextButton({ confirmLeave = true }, Modifier.testTag("leave")) { Text("Verlassen") } }) {
        val list = rememberLazyListState()
        LaunchedEffect(sorted.size) { if (sorted.isNotEmpty()) list.scrollToItem(sorted.size - 1) }
        LazyColumn(Modifier.weight(1f).fillMaxWidth(), list, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(sorted, key = { it.id }) { Bubble(it, record.labels[it.sender] ?: "?") }
        }
        if (state.chat?.historyIncomplete == true) {
            Notice("In diesem Verlauf fehlen Nachrichten. Sie lassen sich nicht mehr abrufen.")
        }
        val blocked = state.chat?.blocked
        when {
            closed -> Notice("Dieser Circle ist geschlossen. Der Verlauf bleibt auf diesem Gerät.")
            blocked != null -> Notice("Blockiert: $blocked")
            else -> {
                state.failure?.let { Notice("Keine Verbindung zum Anbieter: $it") }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(draft, { draft = it }, Modifier.weight(1f).testTag("draft"), placeholder = { Text("Nachricht") }, maxLines = 4)
                    TextButton({
                        model.send(draft)
                        draft = ""
                    }, Modifier.testTag("send"), enabled = draft.isNotBlank()) { Text("Senden") }
                }
            }
        }
    }
    if (confirmLeave) {
        Confirm(
            "Circle verlassen?", "Wer einen Circle verlässt, schließt ihn für alle. Danach kann niemand mehr schreiben.",
            "Verlassen und schließen", { confirmLeave = false }, { model.leave() },
        )
    }
}

@Composable
private fun Notice(text: String) =
    Text(text, Modifier.fillMaxWidth().padding(vertical = 8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun Bubble(message: ChatMessage, sender: String) {
    val colors = MaterialTheme.colorScheme
    val small = MaterialTheme.typography.labelSmall
    Column(Modifier.fillMaxWidth(), horizontalAlignment = if (message.own) Alignment.End else Alignment.Start) {
        if (!message.own) Text(sender, style = small)
        val text = message.text
        Text(
            text ?: "Nicht unterstützte Nachricht",
            Modifier.widthIn(max = 300.dp).background(if (message.own) colors.primary else colors.surfaceVariant, RoundedCornerShape(16.dp))
                .padding(horizontal = 12.dp, vertical = 8.dp),
            color = if (message.own) colors.onPrimary else colors.onSurfaceVariant,
            fontStyle = if (text == null) FontStyle.Italic else null,
        )
        if (message.own) {
            Text(
                when (message.delivery) {
                    ChatMessage.Delivery.NOT_SENT -> "noch nicht gesendet"
                    ChatMessage.Delivery.SENDING -> "wird gesendet …"
                    ChatMessage.Delivery.STORED -> "gespeichert"
                    ChatMessage.Delivery.FAILED -> "nicht angenommen"
                },
                style = small, color = if (message.delivery == ChatMessage.Delivery.FAILED) colors.error else colors.onSurfaceVariant,
            )
        }
    }
}
