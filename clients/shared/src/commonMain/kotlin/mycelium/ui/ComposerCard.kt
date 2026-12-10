package mycelium.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import mycelium.api.LoginState
import mycelium.api.ModelChoice
import mycelium.api.ModelProvider
import mycelium.state.ModelOption
import mycelium.state.ModelStatus
import mycelium.state.PickerAccount
import mycelium.state.anyModelHint
import mycelium.state.favouriteOptions
import mycelium.state.isFavourite
import mycelium.state.matching
import mycelium.state.needsKey

class PickerRefusal(val message: String, val rowId: String, val nodeId: String, val nodeName: String)

class ModelPickerControls(
    val label: String,
    val options: List<ModelOption>,
    val favourites: List<ModelChoice>,
    val providers: List<ModelProvider>,
    val onPickModel: (ModelOption) -> Unit,
    val onPickAny: (() -> Unit)? = null,
    val onFavourite: (ModelOption, Boolean) -> Unit,
    val chosen: ModelChoice? = null,
    val anyChosen: Boolean = false,
    val tooltip: String? = null,
    val accounts: List<PickerAccount> = emptyList(),
    val account: String? = null,
    val onPickAccount: ((String?, (PickerRefusal?) -> Unit) -> Unit)? = null,
    val onMove: (String) -> Unit = {},
    val focus: FocusRequester? = null,
    val problem: String? = null,
    val onSignIn: ((ModelOption) -> Unit)? = null,
    val onSetUp: (() -> Unit)? = null,
    val onAddKey: ((ModelProvider) -> Unit)? = null,
)

private const val ModelMenuTitle = "Model"

private const val AccountSeparator = " · "

private const val NoNodeOnline = "No node online"


private const val AnyAccount = "Any account"

private fun PickerAccount.description(): String = when {
    state != LoginState.SignedIn -> "$label, $usage. Sign in to use it"
    node == null -> "$label, $NoNodeOnline"
    else -> "$label, $usage"
}

@Composable
private fun ModelRow(option: ModelOption, controls: ModelPickerControls, favourite: Boolean, onChoose: (ModelOption) -> Unit) {
    val chosen = controls.chosen?.let(option::isChosen) == true

    MenuItem(
        option.name,
        onClick = { onChoose(option) },
        checked = chosen,
        leadingContent = { Icon(option.agent?.let(::agentIcon) ?: MyIcon.Chat, if (option.available) MyTheme.colors.textMuted else MyTheme.colors.textFaint) },
        greyed = !option.available,
        hintContent = option.status.label?.takeIf { option.available }?.let { status ->
            {
                when (option.status) {
                    ModelStatus.SignIn -> StatusMark(status, Tone.Attention, MyIcon.Key)
                    ModelStatus.AtLimit -> StatusMark(status, Tone.Attention, MyIcon.Clock)
                    else -> StatusMark(status, Tone.Failed, MyIcon.Failed)
                }
            }
        },
        description = "${option.harness}: ${option.name}${(option.where ?: option.status.label.takeIf { option.available })?.let { ", ${it.replaceFirstChar(Char::lowercase)}" }.orEmpty()}",
        trailing = {
            MyButton(
                { controls.onFavourite(option, !favourite) },
                icon = MyIcon.Star,
                description = if (favourite) "Remove from favourites: ${option.name}" else "Add to favourites: ${option.name}",
                size = ButtonSize.Sm,
                selected = favourite,
                muted = !favourite,
            )
        },
    )
}

@Composable
private fun MenuHeading(text: String) {
    Hairline(Modifier.padding(vertical = Tokens.Space.S1))
    Label(text, Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1).semantics { heading() }, Tokens.Type.MetaStrong)
}

@Composable
fun ModelPicker(controls: ModelPickerControls, maxWidth: Dp = Tokens.Size.AccountControl, trigger: (@Composable (open: () -> Unit, expanded: Boolean) -> Unit)? = null) {
    var open by remember { mutableStateOf(false) }

    Box {
        if (trigger != null) {
            trigger({ open = true }, open)
        } else {
            val split = controls.label.lastIndexOf(AccountSeparator).takeIf { controls.account != null && it > 0 }
            val parts = split?.let { listOf(controls.label.substring(0, it), controls.label.substring(it + AccountSeparator.length)) } ?: listOf(controls.label)

            MyButton(
                { open = true },
                Modifier.then(controls.focus?.let { Modifier.focusRequester(it) } ?: Modifier).semantics { controls.problem?.let { error(it) } },
                text = parts.first(),
                keptText = parts.getOrNull(1)?.let { "$AccountSeparator$it" },
                description = "$ModelMenuTitle: ${controls.label}",
                icon = if (controls.anyChosen) MyIcon.Layers else controls.chosen?.agent?.let(::agentIcon) ?: MyIcon.Chat,
                muted = true,
                trailingIcon = MyIcon.ChevronDown,
                selected = open,
                tooltip = controls.tooltip ?: ModelMenuTitle,
                maxWidth = maxWidth,
            )
        }

        if (open) {
            var query by remember { mutableStateOf("") }
            var choosingAccount by remember { mutableStateOf(false) }
            var refusal by remember { mutableStateOf<PickerRefusal?>(null) }
            val focus = remember { FocusRequester() }
            val touch = LocalTouch.current
            val favourites = controls.favourites.favouriteOptions(controls.options, controls.providers)
            val searching = query.isNotBlank()
            val found = controls.options.matching(query)
            val anyListed = controls.onPickAny != null && (!searching || "automatic".contains(query.trim(), ignoreCase = true))

            LaunchedEffect(choosingAccount) {
                if (!touch && !choosingAccount) {
                    focus.requestFocus()
                }
            }

            fun choose(option: ModelOption) {
                if (option.available) {
                    controls.onPickModel(option)
                    open = false

                    if (option.status == ModelStatus.SignIn) {
                        controls.onSignIn?.invoke(option)
                    }
                }
            }

            val noneReady = controls.options.none { it.available && it.status == ModelStatus.Ready }
            val signInFirst = controls.options.firstOrNull { it.available && it.status == ModelStatus.SignIn && it.signInNode != null }.takeIf { controls.onSignIn != null }
            val keyless = controls.providers.filter { it.needsKey() && it.name.contains(query.trim(), ignoreCase = true) }.takeIf { controls.onAddKey != null }.orEmpty()

            fun chooseAccount(rowId: String?) {
                controls.onPickAccount?.invoke(rowId) { problem -> if (problem == null) open = false else refusal = problem }
            }

            MenuPopup(onDismiss = { open = false }, width = Tokens.Size.Menu * 1.75f) {
                if (choosingAccount) {
                    Column(Modifier.semantics { contentDescription = "Account" }) {
                        MenuItem("Back to models", onClick = { choosingAccount = false; refusal = null }, leading = MyIcon.ChevronLeft)
                        MenuLabel("Runs on")
                        MenuItem(AnyAccount, onClick = { chooseAccount(null) }, checked = controls.account == null, description = "$AnyAccount, switches as usage runs out", leading = MyIcon.Refresh)

                        for (row in controls.accounts) {
                            val rowRefusal = refusal?.takeIf { it.rowId == row.id }

                            val needsSignIn = row.state != LoginState.SignedIn

                            MenuItem(
                                if (row.signIn && !needsSignIn) "${row.usage} · ${row.account}" else row.label,
                                leading = MyIcon.Person,
                                trailing = if (needsSignIn) ({ StatusMark(row.usage, Tone.Failed, MyIcon.Failed) }) else null,
                                onClick = { chooseAccount(row.id) },
                                checked = row.id == controls.account,
                                description = row.description(),
                                checkSlot = true,
                            )

                            if (rowRefusal != null) {
                                ErrorBanner(
                                    rowRefusal.message,
                                    onDismiss = { refusal = null },
                                    Modifier.padding(vertical = Tokens.Space.S1),
                                    actions = {
                                        MyButton({ open = false; controls.onMove(rowRefusal.nodeId) }, text = "Move to ${rowRefusal.nodeName}", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                                    },
                                )
                            }
                        }
                    }

                    return@MenuPopup
                }

                Column(Modifier.semantics { contentDescription = ModelMenuTitle }) {
                    TextInput(
                        query,
                        { query = it },
                        label = "Search models",
                        placeholder = "Search models",
                        showLabel = false,
                        leadingIcon = MyIcon.Search,
                        focusRequester = focus,
                        onSubmit = { found.firstOrNull { it.available }?.let(::choose) },
                    )
                    val scroll = rememberLazyListState()

                    LazyColumn(Modifier.heldHeight(Tokens.Size.MenuList).scrollbar(scroll), state = scroll) {
                        if (noneReady && !searching && (signInFirst != null || controls.onSetUp != null)) {
                            item(key = "set-up") {
                                val node = signInFirst?.signInNode
                                val label = if (signInFirst != null && node != null) "Sign in to ${signInFirst.harness} on ${node.name}" else "Add a provider"

                                MenuItem(
                                    label,
                                    onClick = {
                                        open = false

                                        if (signInFirst != null) {
                                            controls.onSignIn?.invoke(signInFirst)
                                        } else {
                                            controls.onSetUp?.invoke()
                                        }
                                    },
                                    description = "No model is ready. $label",
                                    leading = if (signInFirst != null) MyIcon.Key else MyIcon.Plus,
                                )
                                Hairline(Modifier.padding(vertical = Tokens.Space.S1))
                            }
                        }

                        if (anyListed) {
                            item(key = "any") {
                                MenuItem(
                                    "Automatic",
                                    onClick = { controls.onPickAny?.invoke(); open = false },
                                    checked = controls.anyChosen,
                                    description = "Automatic: ${anyModelHint(favourites)}",
                                    leading = MyIcon.Layers,
                                )
                            }
                        }

                        val starred = favourites.matching(query).distinctBy { it.key }

                        if (starred.isNotEmpty()) {
                            item(key = "favourites") { MenuHeading("Favourites") }
                            items(starred, key = { "favourite|${it.key}" }) { ModelRow(it, controls, favourite = true, onChoose = ::choose) }
                        }

                        for ((harness, options) in found.sortedBy { it.section ?: "" }.groupBy { it.section ?: it.harness }) {
                            item(key = "heading|$harness") { MenuHeading(harness) }
                            items(options, key = { "model|${it.key}" }) { ModelRow(it, controls, favourite = controls.favourites.isFavourite(it), onChoose = ::choose) }
                        }

                        items(keyless, key = { "key|${it.id}" }) { provider ->
                            MenuItem(
                                provider.name,
                                onClick = { open = false; controls.onAddKey?.invoke(provider) },
                                leading = providerIcon(provider.kind),
                                hintContent = { StatusMark("Add key", Tone.Attention, MyIcon.Key) },
                                description = "${provider.name}, add key",
                            )
                        }

                        if (found.isEmpty() && keyless.isEmpty() && !anyListed && favourites.matching(query).isEmpty()) {
                            item { MenuLabel("No matching models") }
                        }

                        if (controls.onPickAccount != null && !searching) {
                            item(key = "account") {
                                Hairline(Modifier.padding(vertical = Tokens.Space.S1))
                                MenuItem(
                                    "Account",
                                    onClick = { choosingAccount = true },
                                    description = "Account: ${controls.accounts.firstOrNull { it.id == controls.account }?.label ?: "Any signed-in account"}",
                                    leading = MyIcon.Person,
                                    trailing = { Icon(MyIcon.ChevronRight, MyTheme.colors.textMuted) },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun ComposerCard(
    value: TextFieldValue,
    onValueChange: (TextFieldValue) -> Unit,
    placeholder: String,
    onSubmit: () -> Unit,
    attachments: AttachmentControls,
    subject: BarSubject,
    modifier: Modifier = Modifier,
    error: String? = null,
    assistantActions: AssistantActionControls? = null,
    strip: (@Composable () -> Unit)? = null,
    notice: (@Composable () -> Unit)? = null,
    setup: (@Composable () -> Unit)? = null,
    model: (@Composable () -> Unit)? = null,
    mode: (@Composable () -> Unit)? = null,
) {
    val colors = MyTheme.colors
    val platform = LocalPlatform.current
    val shape = RoundedCornerShape(Tokens.Radius.Card)
    val source = remember { MutableInteractionSource() }

    DisposableEffect(platform, attachments.onAdd) {
        platform?.listenForFiles(attachments.onAdd)

        onDispose { platform?.listenForFiles(null) }
    }

    Column(modifier.fillMaxWidth()) {
        Column(
            Modifier
                .fillMaxWidth()
                .background(colors.bgRaised, shape)
                .border(Tokens.Size.Hairline, colors.border, shape)
                .padding(horizontal = Tokens.Space.S3, vertical = Tokens.Space.S2),
        ) {
            assistantActions?.let { ActionChips(it) }
            AttachmentChips(attachments)

            MessageField(
                text = value,
                onTextChange = onValueChange,
                source = source,
                onSubmit = onSubmit,
                onPaste = {
                    val pasted = platform?.clipboardFiles().orEmpty()

                    attachments.onAdd(pasted)
                    pasted.isNotEmpty()
                },
                onKey = { false },
                onOpenActions = assistantActions?.let { { it.menu.open = true } },
                modifier = Modifier.heightIn(min = 88.dp, max = CardFieldMaxHeight).padding(top = Tokens.Space.S1),
                alignment = Alignment.TopStart,
                placeholder = placeholder,
            )

            val control: @Composable (BarControl) -> Unit = { which ->
                when (which) {
                    BarControl.Attach -> MyButton({ platform?.pickFiles(attachments.onAdd) }, icon = MyIcon.Paperclip, description = "Attach files", muted = true)
                    BarControl.Actions -> assistantActions?.let { ActionsButton(it) }
                    BarControl.Model -> model?.invoke()
                    BarControl.Mode -> mode?.invoke()
                    BarControl.Send -> MyButton(onSubmit, icon = MyIcon.Send, description = "Send", muted = true)
                    else -> Unit
                }
            }

            if (LocalTouch.current && subject.choosesMode) {
                Row(Modifier.fillMaxWidth().horizontalScrollFaded(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
                    control(BarControl.Mode)
                    control(BarControl.Model)
                }

                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                    control(BarControl.Attach)
                    control(BarControl.Send)
                }
            } else {
                ComposerBar(barControls(subject, HarnessReport(models = model != null, modes = mode != null)), render = control)
            }

            notice?.invoke()
        }

        if (strip != null) {
            val stripShape = RoundedCornerShape(bottomStart = Tokens.Radius.Block, bottomEnd = Tokens.Radius.Block)

            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = Tokens.Space.S4)
                    .background(colors.bgPanel, stripShape)
                    .border(Tokens.Size.Hairline, colors.border, stripShape)
                    .padding(horizontal = Tokens.Space.S1, vertical = Tokens.Space.S0_5)
                    .semantics { contentDescription = "Place" },
                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                strip()
            }
        }

        setup?.invoke()

        Row(Modifier.padding(top = Tokens.Space.S1).keptHidden(error == null).semantics { liveRegion = LiveRegionMode.Assertive }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
            Icon(MyIcon.Failed, colors.statusFailed, Tokens.Size.IconSm)
            Label(error ?: " ", style = Tokens.Type.Meta, color = colors.statusFailed)
        }
    }
}

private val CardFieldMaxHeight = 240.dp
