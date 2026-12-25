package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.unit.dp
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.CreateModelProviderRequest
import mycelium.api.ModelProvider
import mycelium.api.UpdateModelProviderRequest
import mycelium.state.AdminKeyPrefix
import mycelium.state.AdminKeyProblem
import mycelium.state.Choice
import mycelium.state.RowVerb
import mycelium.state.Store

private val ProviderKinds = mapOf("OpenAI-compatible" to "openai_compatible", "Anthropic" to "anthropic", "OpenRouter" to "openrouter", "LiteLLM" to "litellm")

private val DataHandling = listOf(Choice("cloud", "Cloud"), Choice("zdr", "Zero data retention"), Choice("private", "Private or on-device only"))

const val SpeechAnchor = "speech"
const val AddSpeechProviderAnchor = "add-speech-provider"
const val AddProviderAnchor = "add-provider"
const val ManageProvidersAnchor = "providers"

private const val OpenRouterUrl = "https://openrouter.ai/api/v1"

@Composable
fun ModelProvidersSettings(store: Store, revealSpeech: Boolean = false, addSpeechProvider: Boolean = false, addProvider: Boolean = false, manageProviders: Boolean = false) {
    val colors = MyTheme.colors
    var providers by remember { mutableStateOf<List<ModelProvider>>(emptyList()) }
    var loaded by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    val loadFailures by store.loadFailures.collectAsState()
    val shown = providers.filter { it.name.contains(query.trim(), ignoreCase = true) }
    val load = { store.load("providers") { providers = store.api.modelProviders(); loaded = true } }
    var expanded by remember { mutableStateOf<String?>(null) }
    var renaming by remember { mutableStateOf<ModelProvider?>(null) }
    var renamed by remember { mutableStateOf("") }
    var search by remember { mutableStateOf("") }
    var adding by remember { mutableStateOf(false) }
    var kind by remember { mutableStateOf("openai_compatible") }
    var name by remember { mutableStateOf("") }
    var baseUrl by remember { mutableStateOf("") }
    var apiKey by remember { mutableStateOf("") }
    var adminKey by remember { mutableStateOf("") }
    var adminKeyFor by remember { mutableStateOf<ModelProvider?>(null) }
    var forSpeech by remember { mutableStateOf(false) }
    var managing by remember { mutableStateOf(manageProviders) }
    val runner = rememberAction()
    val speech = remember { BringIntoViewRequester() }
    val keys = rememberProviderKeys(store) { changed -> providers = providers.replacing(changed) }

    LaunchedEffect(Unit) {
        load()
    }

    LaunchedEffect(addSpeechProvider) {
        if (addSpeechProvider) {
            adding = true
            forSpeech = true
            kind = "openai_compatible"
        }
    }

    LaunchedEffect(addProvider) {
        if (addProvider) {
            adding = true
            forSpeech = false
        }
    }

    LaunchedEffect(revealSpeech, loaded) {
        if (revealSpeech && loaded) {
            withFrameNanos {}
            speech.bringIntoView()
        }
    }

    fun setHostedInEu(provider: ModelProvider, hosted: Boolean) {
        providers = providers.map { if (it.id == provider.id) it.copy(hostedInEu = hosted) else it }
        store.rowActions.run(RowVerb.Update, mapOf("hosted-in-eu:${provider.id}" to provider.name), noun = "provider") {
            providers = providers.map { if (it.id == provider.id) it.copy(hostedInEu = hosted) else it }

            try {
                val updated = store.api.updateModelProvider(provider.id, UpdateModelProviderRequest(hostedInEu = hosted))
                providers = providers.map { if (it.id == updated.id) updated else it }
            } catch (failure: Exception) {
                providers = providers.map { if (it.id == provider.id) it.copy(hostedInEu = !hosted) else it }

                throw failure
            }
        }
    }

    fun add() {
        if (kind == "openrouter" && apiKey.isBlank()) {
            runner.failure = "Enter your OpenRouter API key."

            return
        }

        if (kind == "anthropic" && adminKey.isNotBlank() && !adminKey.trim().startsWith(AdminKeyPrefix)) {
            runner.failure = AdminKeyProblem

            return
        }

        runner {
            val request = when (kind) {
                "openrouter" -> CreateModelProviderRequest("openai_compatible", name.trim().ifEmpty { "OpenRouter" }, OpenRouterUrl, apiKey.trim())
                "litellm" -> CreateModelProviderRequest("openai_compatible", name.trim().ifEmpty { "LiteLLM" }, baseUrl.trim(), apiKey.trim().ifEmpty { null })
                else -> CreateModelProviderRequest(kind, name.trim(), baseUrl.trim().ifEmpty { null }.takeIf { kind == "openai_compatible" }, apiKey.trim().ifEmpty { null }, adminKey.trim().ifEmpty { null }.takeIf { kind == "anthropic" })
            }
            val added = store.api.createModelProvider(request)
            providers = providers.filter { it.id != added.id } + added
            adding = false
            forSpeech = false
            name = ""
            baseUrl = ""
            apiKey = ""
            adminKey = ""
        }
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4)) {
        if (!managing) {
            ChatModelsOverview(store, providers, loaded, onAddProvider = { adding = true; forSpeech = false }, onRefresh = { provider -> store.act { providers = providers.map { if (it.id == provider.id) store.api.refreshModelProvider(provider.id) else it } } }, onManage = { managing = true }, keys = keys)

            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalAlignment = Alignment.CenterVertically) {
                MyButton({ store.openScreen("settings/accounts-and-nodes") }, text = "Advanced", icon = MyIcon.Sliders, muted = true, size = ButtonSize.Sm, description = "Advanced: accounts and nodes")
                MyButton({ adding = true; forSpeech = false }, text = "Add provider", icon = MyIcon.Plus, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            }
        } else {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                BackButton("Chat models", { managing = false })
                Label("Connected providers", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
            }

            ConnectedAgents(store)

            Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Label("API providers", Modifier.weight(1f).semantics { heading() }, Tokens.Type.UiStrong)
                    MyButton({ adding = true; forSpeech = false }, text = "Add a provider", icon = MyIcon.Plus, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                }

                ListSearch(query, { query = it }, "providers")

                ListFrame("providers", loaded, "providers" in loadFailures, shown.size, load, if (query.isBlank()) "No providers." else "No providers match.") {
                    BoxWithConstraints(Modifier.fillMaxWidth()) {
                        val stacked = maxWidth < 480.dp
                        val hostedInEu: @Composable (ModelProvider) -> Unit = { provider ->
                            Checkbox(provider.hostedInEu, "Hosted in the EU, ${provider.name}", { setHostedInEu(provider, !provider.hostedInEu) }, checkedState = "On", uncheckedState = "Off")
                        }

                        Table(
                            listOf(
                                Col("Provider", 110.dp, max = 280.dp, weight = 1f),
                                Col("Key", 88.dp, priority = 1),
                                Col("Models", 96.dp, rigid = true),
                                Col("Data handling", 150.dp, rigid = true, priority = 1),
                                Col("EU", 48.dp, preferred = 48.dp, rigid = true, priority = 1),
                                ActionColumn,
                            ),
                            shown.size,
                            { row, column ->
                                val provider = shown[row]
                                val kindName = ProviderKinds.entries.firstOrNull { it.value == provider.kind }?.key ?: provider.kind

                                when (column) {
                                    0 -> TableCell.Slot(provider.baseUrl ?: kindName, Tokens.Size.IconSm + Tokens.Space.S2) {
                                        Row(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.CenterVertically) {
                                            Icon(providerIcon(provider.kind), colors.textMuted, Tokens.Size.IconSm)

                                            Column {
                                                Label(provider.name, maxLines = 1)
                                                Label(provider.baseUrl ?: kindName, style = Tokens.Type.Meta, color = colors.textFaint, maxLines = 1)
                                            }
                                        }
                                    }

                                    1 -> if (provider.hasAdminKey) {
                                        TableCell.Slot("Ends in ${provider.keyHint}") {
                                            Column {
                                                Label(provider.keyHint?.let { "Ends in $it" } ?: "No key", color = colors.textMuted, maxLines = 1)
                                                Label("Admin key ...${provider.adminKeyHint}", style = Tokens.Type.Meta, color = colors.textFaint, maxLines = 1)
                                            }
                                        }
                                    } else {
                                        TableCell.Text(provider.keyHint?.let { "Ends in $it" } ?: "No key", color = colors.textMuted)
                                    }
                                    2 -> TableCell.Slot(if (provider.models.isEmpty()) "No models found" else modelCount(provider.models.size), Tokens.Space.S8) {
                                        MyButton(
                                            { expanded = if (expanded == provider.id) null else provider.id; search = "" },
                                            text = if (provider.models.isEmpty()) "No models found" else modelCount(provider.models.size),
                                            description = "${if (expanded == provider.id) "Hide" else "Browse"} models from ${provider.name}",
                                            trailingIcon = if (expanded == provider.id) MyIcon.ChevronDown else MyIcon.ChevronRight,
                                            muted = true,
                                            size = ButtonSize.Sm,
                                        )
                                    }

                                    3 -> TableCell.Slot(DataHandling.maxBy { it.name.length }.name, Tokens.Space.S8) {
                                        OptionMenu("Data handling", DataHandling, provider.modelClass, { chosen ->
                                            store.act {
                                                val updated = store.api.updateModelProvider(provider.id, UpdateModelProviderRequest(modelClass = chosen))
                                                providers = providers.map { if (it.id == updated.id) updated else it }
                                            }
                                        }, size = ButtonSize.Sm)
                                    }

                                    4 -> TableCell.Slot { hostedInEu(provider) }

                                    else -> TableCell.Slot {
                                        RowMenu(provider.name) { close ->
                                            MenuItem("Refresh models", onClick = {
                                                close()
                                                store.act { providers = providers.map { if (it.id == provider.id) store.api.refreshModelProvider(provider.id) else it } }
                                            })
                                            MenuItem("Rename", onClick = {
                                                close()
                                                renamed = provider.name
                                                renaming = provider
                                            })
                                            MenuItem(if (provider.keyHint == null) "Add key" else "Replace key", onClick = {
                                                close()
                                                keys.open(provider)
                                            })
                                            if (provider.kind == "anthropic") {
                                                MenuItem(if (provider.hasAdminKey) "Change admin key" else "Add admin key", onClick = {
                                                    close()
                                                    adminKeyFor = provider
                                                })
                                            }

                                            if (provider.hasAdminKey) {
                                                MenuItem("Remove admin key", onClick = {
                                                    close()
                                                    store.act {
                                                        val updated = store.api.updateModelProvider(provider.id, UpdateModelProviderRequest(adminKey = ""))
                                                        providers = providers.map { if (it.id == updated.id) updated else it }
                                                    }
                                                })
                                            }

                                            MenuItem("Remove provider", onClick = {
                                                close()
                                                store.act {
                                                    store.api.deleteModelProvider(provider.id)
                                                    providers = providers.filter { it.id != provider.id }
                                                }
                                            })
                                        }
                                    }
                                }
                            },
                            detail = if (stacked) {
                                { row ->
                                    Row(Modifier.padding(start = Tokens.Space.S2, bottom = Tokens.Space.S1), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                                        hostedInEu(shown[row])
                                        Label("Hosted in the EU", maxLines = 1)
                                    }
                                }
                            } else {
                                null
                            },
                        )
                    }
                }
            }
        }

        renaming?.let { target ->
            val save = {
                renaming = null
                store.act {
                    val updated = store.api.updateModelProvider(target.id, UpdateModelProviderRequest(name = renamed.trim()))
                    providers = providers.map { if (it.id == updated.id) updated else it }
                }
            }

            RenameDialog("Rename provider", "Provider name", renamed, { renamed = it }, save, { renaming = null })
        }

        adminKeyFor?.let { target ->
            AdminKeyDialog(store, target, onSaved = { updated -> providers = providers.map { if (it.id == updated.id) updated else it } }, onDismiss = { adminKeyFor = null })
        }

        val browsing = providers.firstOrNull { it.id == expanded }

        if (browsing != null) {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                Label("${browsing.name} models", Modifier.semantics { heading() }, Tokens.Type.UiStrong)
                TextInput(search, { search = it }, label = "Search ${browsing.name} models")

                val matches = browsing.models.filter { it.contains(search, ignoreCase = true) }

                if (matches.isEmpty()) {
                    Label("No matching models", color = colors.textMuted)
                } else {
                    Table(
                        listOf(Col("Model", 160.dp, weight = 1f, rigid = true)),
                        matches.size,
                        { row, _ -> TableCell.Text(matches[row], Tokens.Type.Code) },
                        lazy = true,
                        rowKey = { matches[it] },
                    )
                }
            }
        }

        if (adding) {
            Column(Modifier.widthIn(max = Tokens.Size.FormColumn), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                Segmented(
                    ProviderKinds.keys.toList(),
                    ProviderKinds.entries.first { it.value == kind }.key,
                    { kind = ProviderKinds.getValue(it) },
                    groupLabel = "Provider type",
                )
                TextInput(name, { name = it }, label = "Name", placeholder = when (kind) {
                    "anthropic" -> "Anthropic"
                    "openrouter" -> "OpenRouter"
                    "litellm" -> "LiteLLM"
                    else -> if (forSpeech) "Example Speech" else "Ollama"
                })

                if (kind == "openai_compatible") {
                    TextInput(baseUrl, { baseUrl = it }, label = "Base URL", placeholder = if (forSpeech) "https://speech.example.com/v1" else "http://localhost:11434/v1", mono = true)
                    if (forSpeech) {
                        Label("Needs an address that offers a speech-to-text model, such as whisper-1.", style = Tokens.Type.Meta, color = colors.textMuted)
                    }
                }

                if (kind == "litellm") {
                    TextInput(baseUrl, { baseUrl = it }, label = "Base URL", placeholder = "http://localhost:4000", mono = true)
                }

                TextInput(apiKey, { apiKey = it }, label = when (kind) {
                    "openai_compatible" -> "API key, if the endpoint needs one"
                    "litellm" -> "API key, if the proxy needs one"
                    else -> "API key"
                }, mono = true, masked = true, onSubmit = ::add)

                if (kind == "anthropic") {
                    TextInput(adminKey, { adminKey = it }, label = "Admin API key (optional)", hint = "Create one in the Anthropic Console under Settings, Admin keys. It starts with $AdminKeyPrefix.", mono = true, masked = true, onSubmit = ::add)
                }

                runner.failure?.let { ErrorBanner(it, onDismiss = { runner.failure = null }) }

                FlowRow(horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                    MyButton(::add, text = "Add provider", variant = ButtonVariant.Outline)
                    MyButton(
                        {
                            adding = false
                            forSpeech = false
                            name = ""
                            baseUrl = ""
                            apiKey = ""
                            adminKey = ""
                            runner.failure = null
                        },
                        text = "Cancel",
                        muted = true,
                    )
                }
            }
        }

        Column(Modifier.bringIntoViewRequester(speech), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
            Label("Speech", Modifier.semantics { heading() }, Tokens.Type.UiStrong)

            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
                Spacer(Modifier.weight(1f))
                MyButton({ store.openScreen("settings/dictation") }, text = "Dictation settings", description = "Open Dictation settings", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
            }
        }
    }
}
