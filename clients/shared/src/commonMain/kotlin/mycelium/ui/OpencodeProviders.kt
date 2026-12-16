package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.ModelProvider
import mycelium.state.Store

private const val ProvidersList = "opencode-providers"

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun OpencodeProvidersDialog(store: Store, onClose: () -> Unit) {
    val colors = MyTheme.colors
    val loadFailures by store.loadFailures.collectAsState()
    var providers by remember { mutableStateOf<List<ModelProvider>?>(null) }
    var chosen by remember { mutableStateOf(emptySet<String>()) }
    val runner = rememberAction()
    val listed = providers
    val load = {
        store.load(ProvidersList) {
            val loaded = store.api.modelProviders()
            providers = loaded
            chosen = loaded.filter { it.usedByOpencode }.map { it.id }.toSet()
        }
    }

    LaunchedEffect(Unit) {
        load()
    }

    Dialog(onDismiss = onClose) {
        Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label("Providers OpenCode can use", Modifier.semantics { heading() }, Tokens.Type.Title)
            Label("Keys come from Chat models. A node gets a key only while a chat needs it.", color = colors.textMuted)
        }

        if (listed == null && ProvidersList in loadFailures) {
            LoadFailedState("providers", load)
        } else if (listed == null) {
            Label("Loading providers", color = colors.textMuted)
        } else if (listed.isEmpty()) {
            Label("No providers in Chat models yet.", color = colors.textMuted)
        } else {
            Column(dialogBody()) {
                for (provider in listed.sortedBy { it.name.lowercase() }) {
                    val on = provider.id in chosen
                    val toggle = { chosen = if (on) chosen - provider.id else chosen + provider.id }

                    Row(Modifier.fillMaxWidth().heightIn(min = Tokens.Size.ControlLg), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(on, provider.name, toggle, checkedState = "On", uncheckedState = "Off")
                        Label(provider.name, Modifier.weight(1f))
                        Label(provider.keyHint?.let { "Key ending ${it.trimStart('\u2022')}" } ?: "No key needed", style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
                    }
                }
            }
        }

        Row {
            MyButton({ onClose(); store.openScreen("settings/chat-models/$AddProviderAnchor") }, text = "Add a provider", icon = MyIcon.Plus, size = ButtonSize.Sm, variant = ButtonVariant.Outline)
        }

        runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            MyButton(onClose, text = "Cancel", muted = true)

            if (listed != null) {
                MyButton({
                    if (!runner.running) {
                        runner {
                            store.api.chooseOpencodeProviders(listed.map { it.id }.filter { it in chosen })
                            store.refreshNodes()
                            onClose()
                        }
                    }
                }, text = if (runner.running) "Saving" else "Save", reserve = listOf("Saving", "Save"), variant = ButtonVariant.Primary)
            }
        }
    }
}
