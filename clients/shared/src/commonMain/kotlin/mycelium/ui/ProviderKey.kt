package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.ModelProvider
import mycelium.api.UpdateModelProviderRequest
import mycelium.state.ModelOption
import mycelium.state.Store

class ProviderKeys(val open: (ModelProvider) -> Unit, val openFor: (ModelOption) -> Unit, val saving: String?)

@Composable
fun rememberProviderKeys(store: Store, providers: List<ModelProvider>, onChanged: (ModelProvider) -> Unit): ProviderKeys {
    var editing by remember { mutableStateOf<ModelProvider?>(null) }
    var saving by remember { mutableStateOf<String?>(null) }

    fun save(provider: ModelProvider, key: String) {
        store.act {
            onChanged(provider.copy(keyHint = "••••" + key.takeLast(4).takeIf { key.length >= 12 }.orEmpty()))
            saving = provider.id

            try {
                onChanged(store.api.updateModelProvider(provider.id, UpdateModelProviderRequest(apiKey = key)))
            } catch (failure: Exception) {
                onChanged(provider)
                throw failure
            } finally {
                saving = null
            }
        }
    }

    editing?.let { provider ->
        ProviderKeyDialog(provider, onSave = { key -> editing = null; save(provider, key) }, onDismiss = { editing = null })
    }

    return ProviderKeys(
        open = { editing = it },
        openFor = { option -> providers.firstOrNull { it.id == option.providerId }?.let { editing = it } },
        saving = saving,
    )
}

@Composable
fun ProviderKeyDialog(provider: ModelProvider, onSave: (String) -> Unit, onDismiss: () -> Unit) {
    var key by remember(provider.id) { mutableStateOf("") }
    var problem by remember(provider.id) { mutableStateOf<String?>(null) }
    val replacing = provider.keyHint != null
    val action = if (replacing) "Replace key" else "Add key"

    fun submit() {
        if (key.isBlank()) {
            problem = "Enter an API key for ${provider.name}"

            return
        }

        onSave(key.trim())
    }

    Dialog(onDismiss) {
        Label("$action for ${provider.name}", Modifier.semantics { heading() }, Tokens.Type.Title)

        TextInput(
            key,
            { key = it; problem = null },
            label = "API key",
            hint = if (replacing) "The current key ends in ${provider.keyHint}. Mycelium checks the new key with ${provider.name} and refreshes its models." else "Mycelium checks the key with ${provider.name} and refreshes its models.",
            error = problem,
            mono = true,
            masked = true,
            onSubmit = ::submit,
        )

        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
            Spacer(Modifier.weight(1f))
            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(::submit, text = action, icon = MyIcon.Key, variant = ButtonVariant.Primary)
        }
    }
}

fun List<ModelProvider>.replacing(changed: ModelProvider): List<ModelProvider> = map { if (it.id == changed.id) changed else it }
