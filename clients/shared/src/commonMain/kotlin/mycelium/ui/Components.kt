package mycelium.ui

import kotlin.math.roundToInt
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.focus.focusProperties
import androidx.compose.foundation.focusGroup
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.clickable
import androidx.compose.foundation.hoverable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsHoveredAsState
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.foundation.focusable
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import mycelium.api.ApiException
import mycelium.api.ControlPlaneUnreachable
import mycelium.api.ConversationStatus

val ControlShape = RoundedCornerShape(Tokens.Radius.Control)
val BlockShape = RoundedCornerShape(Tokens.Radius.Block)
val FloatShape = RoundedCornerShape(Tokens.Radius.Float)
val SegmentShape = RoundedCornerShape(Tokens.Radius.Control - Tokens.Space.S0_5)

private val DashLength = 6.dp
private val DashGap = 4.dp

internal fun dashes(unit: Float) = PathEffect.dashPathEffect(floatArrayOf(DashLength.value * unit, DashGap.value * unit))

fun Modifier.dashedBlockOutline(colour: Color): Modifier = drawBehind {
    drawRoundRect(colour, cornerRadius = CornerRadius(Tokens.Radius.Block.toPx()), style = Stroke(Tokens.Size.Hairline.toPx(), pathEffect = dashes(density)))
}

fun Modifier.controlEdge(width: Dp, colour: Color, shape: Shape = RectangleShape): Modifier = border(width, colour, shape)

@Composable
fun Modifier.floating(shape: Shape = FloatShape): Modifier {
    val colors = MyTheme.colors

    return shadow(Tokens.Space.S2, shape, ambientColor = colors.shadowFloat, spotColor = colors.shadowFloat).background(colors.bgRaised, shape)
}

@Composable
fun touchMin(base: Dp): Dp = if (LocalTouch.current) maxOf(base, Tokens.Size.Touch) else densed(base)

@Composable
fun rowHeight(): Dp = touchMin(Tokens.Size.Row)

@Composable
fun barHeight(): Dp = if (LocalTouch.current) Tokens.Size.BarTouch else densed(Tokens.Size.Bar)

enum class LabelDecoration { Underline, DottedUnderline }

private val DottedUnderlineOffset = 6.dp

private val DottedUnderlineThickness = 1.5.dp

@Composable
fun Label(
    text: String,
    modifier: Modifier = Modifier,
    style: TextStyle = Tokens.Type.Ui,
    color: Color = MyTheme.colors.text,
    maxLines: Int = Int.MAX_VALUE,
    overflow: TextOverflow = if (maxLines == 1) TextOverflow.Ellipsis else TextOverflow.Clip,
    decoration: LabelDecoration? = null,
    onCut: (Boolean) -> Unit = {},
) {
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val dots = MyTheme.colors.textMuted
    val dotted = if (decoration == LabelDecoration.DottedUnderline) {
        Modifier.drawBehind {
            layout?.let { held ->
                val y = held.firstBaseline + DottedUnderlineOffset.toPx()
                val thickness = DottedUnderlineThickness.toPx()

                drawLine(dots, Offset(0f, y), Offset(held.size.width.toFloat(), y), thickness, StrokeCap.Round, PathEffect.dashPathEffect(floatArrayOf(0f, thickness * 2), 0f))
            }
        }
    } else {
        Modifier
    }

    BasicText(
        text,
        modifier.then(dotted),
        style.themed().copy(color = color, textDecoration = if (decoration == LabelDecoration.Underline) TextDecoration.Underline else null),
        onTextLayout = {
            layout = it
            onCut(it.hasVisualOverflow)
        },
        maxLines = maxLines,
        overflow = overflow,
    )
}

@Composable
fun Hairline(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth().height(Tokens.Size.Hairline).background(MyTheme.colors.border))
}

@Composable
fun VerticalHairline(modifier: Modifier = Modifier) {
    Box(modifier.fillMaxHeight().width(Tokens.Size.Hairline).background(MyTheme.colors.border))
}

@Composable
fun Modifier.focusRing(focused: State<Boolean>, shape: Shape = RectangleShape, inside: Boolean = false, always: Boolean = false): Modifier {
    val ring = MyTheme.colors.focus
    val inputMode = LocalInputModeManager.current

    return drawWithContent {
        drawContent()

        if (focused.value && (always || inputMode.inputMode == InputMode.Keyboard)) {
            val stroke = Tokens.Size.FocusRing.toPx()
            val grow = if (inside) -stroke / 2 else Tokens.Size.FocusOffset.toPx() + stroke / 2
            val corner = if (shape is RoundedCornerShape) shape.topStart.toPx(size, this) else 0f
            val radius = (corner + grow).coerceAtLeast(0f)

            drawRoundRect(
                color = ring,
                topLeft = Offset(-grow, -grow),
                size = Size(size.width + grow * 2, size.height + grow * 2),
                cornerRadius = CornerRadius(radius),
                style = Stroke(stroke),
            )
        }
    }
}

internal fun Modifier.keepsEscapeWhileFilled(filled: Boolean): Modifier = onKeyEvent { filled && it.type == KeyEventType.KeyDown && it.key == Key.Escape }

@Composable
fun Modifier.pressable(
    onClick: () -> Unit,
    role: Role? = Role.Button,
    description: String? = null,
    shape: Shape = RectangleShape,
    base: Color = Color.Transparent,
    selected: Boolean = false,
    stateDescription: String? = null,
    ringInside: Boolean = false,
    source: MutableInteractionSource = remember { MutableInteractionSource() },
): Modifier {
    val hovered = source.collectIsHoveredAsState()
    val focused = source.collectIsFocusedAsState()
    val colors = MyTheme.colors

    return this
        .focusRing(focused, shape, ringInside)
        .clip(shape)
        .drawBehind {
            val background = when {
                selected -> colors.bgSelected
                hovered.value && base == Color.Transparent -> colors.bgHover
                hovered.value -> lerp(base, colors.text, 0.12f)
                else -> base
            }

            drawRect(background)
        }
        .hoverable(source)
        .clickable(interactionSource = source, indication = null, role = role, onClick = onClick)
        .semantics {
            if (description != null) {
                contentDescription = description
            }

            if (stateDescription != null) {
                this.stateDescription = stateDescription
            }
        }
}

@Composable
fun Modifier.hoverHighlight(selected: Boolean = false): Modifier {
    val source = remember { MutableInteractionSource() }
    val hovered by source.collectIsHoveredAsState()
    val colors = MyTheme.colors

    return this.hoverable(source).drawBehind {
        when {
            selected -> drawRect(colors.bgSelected)
            hovered -> drawRect(colors.bgHover)
        }
    }
}

enum class ButtonVariant { Ghost, Outline, Filled, Primary, Danger }

enum class ButtonSize { Sm, Md, Lg }

@Composable
fun MyButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    text: String? = null,
    icon: MyIcon? = null,
    description: String? = null,
    variant: ButtonVariant = ButtonVariant.Ghost,
    size: ButtonSize = ButtonSize.Md,
    muted: Boolean = false,
    selected: Boolean = false,
    trailingIcon: MyIcon? = null,
    tooltip: String? = if (text == null) description else null,
    fill: Boolean = false,
    stateDescription: String? = null,
    maxWidth: Dp? = null,
    iconColour: Color? = null,
    wraps: Boolean = false,
    keptText: String? = null,
    flush: Boolean = false,
    reserve: List<String> = emptyList(),
    role: Role = Role.Button,
) {
    val colors = MyTheme.colors
    val source = remember { MutableInteractionSource() }
    val height = touchMin(
        when (size) {
            ButtonSize.Sm -> Tokens.Size.ControlSm
            ButtonSize.Md -> Tokens.Size.ControlMd
            ButtonSize.Lg -> Tokens.Size.ControlLg
        },
    )
    val padding = when (size) {
        ButtonSize.Sm -> Tokens.Space.S1_5
        ButtonSize.Md -> Tokens.Space.S2
        ButtonSize.Lg -> Tokens.Space.S3
    }
    val gap = if (size == ButtonSize.Sm) Tokens.Space.S1 else Tokens.Space.S1_5
    val iconSize = if (size == ButtonSize.Sm) Tokens.Size.IconSm else Tokens.Size.IconMd
    val contentColor = when {
        variant == ButtonVariant.Primary || (variant == ButtonVariant.Filled && selected) -> colors.onAccent
        variant == ButtonVariant.Danger -> colors.statusFailed
        muted -> colors.textMuted
        else -> colors.text
    }
    val textStyle = (if (size == ButtonSize.Sm) Tokens.Type.Meta else Tokens.Type.Ui).let {
        if (variant == ButtonVariant.Primary) it.copy(fontWeight = Tokens.Type.UiStrong.fontWeight) else it
    }
    val sized = when {
        text == null -> modifier.size(height)
        fill -> modifier.fillMaxWidth().heightIn(min = height)
        else -> modifier.heightIn(min = height)
    }
    val outlined = if (variant == ButtonVariant.Outline) sized.background(colors.bgSelected, ControlShape) else sized

    Box(if (fill) Modifier.fillMaxWidth() else Modifier) {
        Row(
            outlined
                .pressable(
                    onClick = onClick,
                    role = role,
                    description = description,
                    shape = ControlShape,
                    base = when {
                        variant == ButtonVariant.Primary || (variant == ButtonVariant.Filled && selected) -> colors.accent
                        variant == ButtonVariant.Filled -> colors.bgHover
                        else -> Color.Transparent
                    },
                    selected = selected && variant != ButtonVariant.Filled,
                    stateDescription = stateDescription,
                    source = source,
                )
                .padding(horizontal = if (text == null || flush) 0.dp else padding),
            horizontalArrangement = Arrangement.spacedBy(gap, if (fill) Alignment.Start else Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Icon(icon, iconColour ?: contentColor, iconSize)
            }

            if (text != null) {
                val iconSlots = listOfNotNull(icon, trailingIcon).size
                val textMaxWidth = maxWidth?.let { it - padding * 2 - (iconSize + gap) * iconSlots }
                val style = textStyle.themed().copy(color = contentColor)

                if (keptText == null) {
                    Box((if (fill) Modifier.weight(1f) else Modifier).then(if (textMaxWidth != null) Modifier.widthIn(max = textMaxWidth) else Modifier), contentAlignment = if (fill) Alignment.CenterStart else Alignment.Center) {
                        if (reserve.isNotEmpty()) {
                            val strong = style.copy(fontWeight = Tokens.Type.UiStrong.fontWeight)

                            for (label in reserve + text) {
                                for (weighted in listOf(style, strong)) {
                                    BasicText(label, Modifier.alpha(0f).clearAndSetSemantics {}, style = weighted, maxLines = 1, softWrap = false)
                                }
                            }
                        }

                        BasicText(
                            text,
                            style = style,
                            softWrap = wraps,
                            overflow = if (textMaxWidth != null || fill) TextOverflow.Ellipsis else TextOverflow.Visible,
                        )
                    }
                } else {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        BasicText(text, if (textMaxWidth != null) Modifier.widthIn(max = textMaxWidth) else Modifier, style = style, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        BasicText(keptText, style = style, maxLines = 1, softWrap = false)
                    }
                }
            }

            if (trailingIcon != null) {
                Icon(trailingIcon, contentColor, iconSize)
            }
        }

        if (tooltip != null) {
            Tooltip(tooltip, source)
        }
    }
}

fun Modifier.keptHidden(hidden: Boolean): Modifier = if (!hidden) this else this
    .alpha(0f)
    .clearAndSetSemantics {}
    .focusProperties { onEnter = { cancelFocusChange() } }
    .focusGroup()
    .pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                awaitPointerEvent(PointerEventPass.Initial).changes.forEach { it.consume() }
            }
        }
    }

@Composable
fun Modifier.heldHeight(max: Dp): Modifier {
    val density = LocalDensity.current
    var held by remember { mutableStateOf<Dp?>(null) }
    val sized = held

    return this
        .then(if (sized == null) Modifier.heightIn(max = max) else Modifier.height(sized))
        .onSizeChanged {
            if (held == null) {
                held = with(density) { it.height.toDp() }
            }
        }
}

data class SplitAlternative(val label: String, val onClick: () -> Unit, val hint: String? = null, val separated: Boolean = false, val icon: MyIcon? = null, val available: Boolean = true)

@Composable
fun SplitButton(
    text: String,
    onClick: () -> Unit,
    alternatives: List<SplitAlternative>,
    modifier: Modifier = Modifier,
    variant: ButtonVariant = ButtonVariant.Primary,
    size: ButtonSize = ButtonSize.Md,
    description: String? = null,
    menuWidth: Dp = Tokens.Size.Menu,
    menuLabel: String? = null,
    icon: MyIcon? = null,
    muted: Boolean = false,
    menuDescription: String? = null,
) {
    var open by remember { mutableStateOf(false) }
    val verb = text.replaceFirstChar { it.lowercase() }

    Row(modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Size.Hairline), verticalAlignment = Alignment.CenterVertically) {
        MyButton(onClick, text = text, icon = icon, variant = variant, size = size, description = description, muted = muted)

        Box {
            MyButton(
                { open = true },
                icon = MyIcon.ChevronDown,
                variant = variant,
                size = size,
                muted = muted,
                description = menuDescription ?: "More ways to $verb",
                selected = open,
                stateDescription = if (open) "Expanded" else "Collapsed",
            )

            if (open) {
                MenuPopup(onDismiss = { open = false }, width = menuWidth) {
                    if (menuLabel != null) {
                        MenuLabel(menuLabel)
                    }

                    for (alternative in alternatives) {
                        if (alternative.separated) {
                            Hairline(Modifier.padding(vertical = Tokens.Space.S1))
                        }

                        MenuItem(alternative.label, { open = false; alternative.onClick() }, hint = alternative.hint, leading = alternative.icon, greyed = !alternative.available)
                    }
                }
            }
        }
    }
}

@Composable
fun Bar(
    modifier: Modifier = Modifier,
    chrome: Boolean = false,
    startPadding: Dp = Tokens.Space.S3,
    gap: Dp = Tokens.Space.S2,
    content: @Composable RowScope.() -> Unit,
) {
    val colors = MyTheme.colors

    Column(modifier.background(if (chrome) colors.bgChrome else colors.bgContent)) {
        Row(
            Modifier.fillMaxWidth().height(barHeight()).padding(start = startPadding, end = Tokens.Space.S2),
            horizontalArrangement = Arrangement.spacedBy(gap),
            verticalAlignment = Alignment.CenterVertically,
            content = content,
        )
        Hairline()
    }
}

@Composable
fun OpenListButton(description: String = "Conversations") {
    val openList = LocalOpenList.current ?: return

    if (LocalTouch.current) {
        MyButton(openList, icon = MyIcon.Menu, description = description, muted = true)
    } else {
        MyButton(openList, icon = MyIcon.PanelLeft, description = "Show the sidebar", tooltip = "Show the sidebar (Ctrl or Cmd+B)", muted = true)
    }
}

@Composable
fun BarTitle(text: String, modifier: Modifier = Modifier) {
    Label(text, modifier.semantics { heading() }, Tokens.Type.Title, maxLines = 1)
}

@Composable
fun PanelTitle(text: String, modifier: Modifier = Modifier) {
    PanelLeading()
    BarTitle(text, modifier)
}

@Composable
fun PanelLeading() {
    val back = LocalPanelBack.current ?: return

    OpenListButton()
    MyButton(back, icon = MyIcon.ChevronLeft, description = "Back to conversation", muted = true)
}

@Composable
fun StatusGlyph(status: ConversationStatus, size: Dp = Tokens.Size.IconSm) {
    val colors = MyTheme.colors
    val (icon, tint) = when (status) {
        ConversationStatus.Input -> MyIcon.Alert to colors.statusAttention
        ConversationStatus.Failed -> MyIcon.Failed to colors.statusFailed
        ConversationStatus.Review -> MyIcon.Review to colors.statusAttention
        ConversationStatus.Working -> MyIcon.Working to colors.statusWorking
        ConversationStatus.Done -> MyIcon.Check to colors.textMuted
    }

    Icon(icon, tint, size)
}

enum class Tone { Working, Attention, Failed, Muted, Done }

@Composable
fun StatusMark(text: String, tone: Tone, icon: MyIcon, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val markColor = when (tone) {
        Tone.Working -> colors.statusWorking
        Tone.Attention -> colors.statusAttention
        Tone.Failed -> colors.statusFailed
        Tone.Muted -> colors.textMuted
        Tone.Done -> colors.statusDone
    }
    val wordColor = if (tone == Tone.Failed) colors.statusFailed else colors.textMuted

    Row(modifier, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1), verticalAlignment = Alignment.CenterVertically) {
        Icon(icon, markColor, Tokens.Size.IconSm)
        Label(text, style = Tokens.Type.Meta, color = wordColor, maxLines = 1)
    }
}

@Composable
fun UpdateBadge(version: String, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors
    val shape = RoundedCornerShape(Tokens.Radius.Full)

    Row(
        modifier
            .background(colors.statusWorking.copy(alpha = 0.14f), shape)
            .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S0_5),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(MyIcon.Refresh, colors.statusWorking, Tokens.Size.IconSm)
        Label("$version available", style = Tokens.Type.Meta, color = colors.text, maxLines = 1)
    }
}

@Composable
fun Dot(color: Color, hollow: Boolean = false, size: Dp = Tokens.Size.Dot) {
    val shape = RoundedCornerShape(Tokens.Radius.Full)
    val base = Modifier.size(size)

    Box(if (hollow) base.controlEdge(Tokens.Size.Hairline, color, shape) else base.background(color, shape))
}

private const val TagTint = 0.16f

@Composable
fun Tag(text: String, icon: MyIcon? = null, colour: Color? = null) {
    Row(
        Modifier
            .height(Tokens.Size.ControlSm)
            .background(colour?.copy(alpha = TagTint) ?: MyTheme.colors.bgHover, ControlShape)
            .padding(horizontal = Tokens.Space.S1_5),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, MyTheme.colors.textMuted, Tokens.Size.IconSm, Modifier.clearAndSetSemantics {})
        }

        Label(text, style = Tokens.Type.Meta, color = colour ?: MyTheme.colors.textMuted, maxLines = 1)
    }
}

@Composable
fun TextInput(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    error: String? = null,
    mono: Boolean = false,
    large: Boolean = false,
    showLabel: Boolean = true,
    onSubmit: (() -> Unit)? = null,
    masked: Boolean = false,
    leadingIcon: MyIcon? = null,
    hint: String? = null,
    errorAbove: Boolean = false,
    invalid: Boolean = false,
    readOnly: Boolean = false,
    focusRequester: FocusRequester? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val colors = MyTheme.colors
    val source = remember { MutableInteractionSource() }
    val focused = source.collectIsFocusedAsState()
    val height = touchMin(if (large) Tokens.Size.ControlLg else Tokens.Size.ControlMd)
    val borderColor = if (error != null || invalid) colors.statusFailed else colors.borderControl
    val base = if (mono) Tokens.Type.Code else Tokens.Type.Ui
    var revealed by remember { mutableStateOf(false) }

    Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        if (showLabel) {
            Label(label, style = Tokens.Type.MetaStrong, color = colors.textMuted)
        }

        if (errorAbove) {
            hint?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted) }
            error?.let { Label(it, style = Tokens.Type.MetaStrong, color = colors.statusFailed) }
        }

        BasicTextField(
            value = value,
            onValueChange = onValueChange,
            singleLine = true,
            readOnly = readOnly,
            visualTransformation = if (masked && !revealed) PasswordVisualTransformation() else VisualTransformation.None,
            textStyle = base.themed().copy(color = colors.text),
            cursorBrush = SolidColor(colors.text),
            interactionSource = source,
            keyboardOptions = KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { onSubmit?.invoke() }),
            modifier = Modifier.keepsEscapeWhileFilled(value.isNotEmpty())
                .fillMaxWidth()
                .height(height)
                .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                .focusRing(focused, ControlShape, always = true)
                .background(colors.bgContent, ControlShape)
                .controlEdge(Tokens.Size.Hairline, borderColor, ControlShape)
                .semantics {
                    contentDescription = if (errorAbove) listOfNotNull(label, hint, error?.let { "Error: $it" }).joinToString(". ") else if (error != null) "$label. Error: $error" else if (invalid) "$label. Error" else label
                },
            decorationBox = { inner ->
                Row(Modifier.fillMaxSize().padding(horizontal = Tokens.Space.S2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), verticalAlignment = Alignment.CenterVertically) {
                    if (leadingIcon != null) {
                        Icon(leadingIcon, colors.textMuted, Tokens.Size.IconSm)
                    }

                    Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                        if (value.isEmpty() && placeholder.isNotEmpty()) {
                            Label(placeholder, style = base, color = colors.textFaint, maxLines = 1)
                        }

                        inner()
                    }

                    if (masked) {
                        MyButton({ revealed = !revealed }, text = if (revealed) "Hide" else "Show", reserve = listOf("Hide", "Show"), description = "${if (revealed) "Hide" else "Show"} $label", size = ButtonSize.Sm, muted = true)
                    }

                    trailing?.invoke()
                }
            },
        )

        if (errorAbove) {
            return@Column
        }

        if (error != null) {
            Label(error, style = Tokens.Type.MetaStrong, color = colors.statusFailed)
        } else if (hint != null) {
            Label(hint, style = Tokens.Type.Meta, color = colors.textMuted)
        }
    }
}

@Composable
fun ReplyField(
    label: String,
    sendDescription: String,
    onSend: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String = "",
    hint: String? = null,
    showLabel: Boolean = true,
    sendText: String? = null,
) {
    var reply by remember { mutableStateOf("") }

    fun send() {
        if (reply.isNotBlank()) {
            onSend(reply)
            reply = ""
        }
    }

    TextInput(reply, { reply = it }, label, modifier, placeholder = placeholder, hint = hint, showLabel = showLabel, onSubmit = ::send, trailing = {
        if (sendText != null) {
            MyButton(::send, text = sendText, description = sendDescription, variant = ButtonVariant.Outline, size = ButtonSize.Sm)
        } else {
            MyButton(::send, icon = MyIcon.Send, description = sendDescription, muted = true)
        }
    })
}

@Composable
fun TextArea(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    mono: Boolean = false,
    minLines: Int = 4,
    error: String? = null,
    errorAbove: Boolean = false,
    focus: FocusRequester? = null,
    hint: String? = null,
    labelAsHeading: Boolean = false,
) {
    val colors = MyTheme.colors
    val source = remember { MutableInteractionSource() }
    val focused = source.collectIsFocusedAsState()
    val borderColor = if (error != null) colors.statusFailed else colors.borderControl
    val base = if (mono) Tokens.Type.Code else Tokens.Type.Ui

    Column(modifier, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        if (labelAsHeading) {
            Label(label, Modifier.semantics { heading() }, Tokens.Type.Display)
        } else {
            Label(label, style = Tokens.Type.MetaStrong, color = colors.textMuted)
        }

        if (hint != null) {
            Label(hint, style = Tokens.Type.Meta, color = colors.textMuted)
        }

        if (error != null && errorAbove) {
            Label(error, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed)
        }

        BasicTextField(
            value = value,
            onValueChange = onValueChange,
            minLines = minLines,
            textStyle = base.themed().copy(color = colors.text),
            cursorBrush = SolidColor(colors.text),
            interactionSource = source,
            modifier = Modifier.keepsEscapeWhileFilled(value.isNotEmpty())
                .fillMaxWidth()
                .then(if (focus != null) Modifier.focusRequester(focus) else Modifier)
                .focusRing(focused, ControlShape, always = true)
                .background(colors.bgContent, ControlShape)
                .controlEdge(Tokens.Size.Hairline, borderColor, ControlShape)
                .padding(Tokens.Space.S2)
                .semantics {
                    contentDescription = if (error != null) "$label. Error: $error" else label
                },
        )

        if (error != null && !errorAbove) {
            Label(error, Modifier.semantics { liveRegion = LiveRegionMode.Assertive }, Tokens.Type.MetaStrong, colors.statusFailed)
        }
    }
}

@Composable
fun Segmented(options: List<String>, selected: String, onSelect: (String) -> Unit, groupLabel: String, modifier: Modifier = Modifier, stretch: Boolean = false) {
    val colors = MyTheme.colors

    Row(
        modifier
            .background(colors.bgPanel, ControlShape)
            .padding(Tokens.Space.S0_5)
            .semantics { contentDescription = groupLabel },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5),
    ) {
        for (option in options) {
            val on = option == selected

            Box(
                (if (stretch) Modifier.weight(1f) else Modifier)
                    .height(touchMin(Tokens.Size.ControlSm))
                    .pressable(
                        onClick = { onSelect(option) },
                        role = Role.RadioButton,
                        shape = SegmentShape,
                        selected = on,
                        ringInside = true,
                    )
                    .semantics { this.selected = on }
                    .padding(horizontal = Tokens.Space.S2),
                contentAlignment = Alignment.Center,
            ) {
                Label(option, style = Tokens.Type.Meta, color = if (on) colors.text else colors.textMuted, maxLines = 1)
            }
        }
    }
}

@Composable
fun TabRow(options: List<String>, selected: String, onSelect: (String) -> Unit, groupLabel: String, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors

    Row(modifier.fillMaxWidth().semantics { contentDescription = groupLabel }, horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        for (option in options) {
            val on = option == selected

            Column(
                Modifier
                    .heightIn(min = rowHeight())
                    .pressable({ onSelect(option) }, role = Role.Tab, shape = ControlShape, ringInside = true)
                    .semantics { this.selected = on }
                    .padding(horizontal = Tokens.Space.S2),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Label(option, style = if (on) Tokens.Type.UiStrong else Tokens.Type.Ui, color = if (on) colors.text else colors.textMuted, maxLines = 1)
                Box(Modifier.width(Tokens.Space.S6).height(Tokens.Size.FocusRing).background(if (on) colors.text else Color.Transparent))
            }
        }
    }
}

suspend fun attempt(unreachable: String = ControlPlaneUnreachable, block: suspend () -> Unit): String? =
    try {
        block()
        null
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (problem: ApiException) {
        problem.message
    } catch (_: Exception) {
        unreachable
    }

@Stable
class ActionRunner(private val scope: CoroutineScope, private val unreachable: String) {
    var running by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)

    operator fun invoke(block: suspend () -> Unit) {
        failure = null
        running = true
        scope.launch {
            failure = attempt(unreachable, block)
            running = false
        }
    }
}

@Composable
fun rememberAction(vararg keys: Any?, unreachable: String = ControlPlaneUnreachable): ActionRunner {
    val scope = rememberCoroutineScope()

    return remember(scope, unreachable, *keys) { ActionRunner(scope, unreachable) }
}

@Composable
fun MenuPopup(onDismiss: () -> Unit, modifier: Modifier = Modifier, width: Dp = Tokens.Size.Menu, sheetOnTouch: Boolean = true, loading: Boolean = false, content: @Composable () -> Unit) {
    val colors = MyTheme.colors

    if (LocalTouch.current && sheetOnTouch) {
        BottomSheet(onDismiss, loading = loading) {
            Column(Modifier.padding(horizontal = Tokens.Space.S2)) { content() }
        }

        return
    }

    val gap = with(LocalDensity.current) { Tokens.Space.S1.roundToPx() }
    val anchor = remember(gap) { BelowAnchor(gap) }
    val room = with(LocalDensity.current) { anchor.room.takeIf { it < Int.MAX_VALUE }?.toDp() ?: Dp.Unspecified }

    Popup(popupPositionProvider = anchor, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        Column(
            modifier
                .width(width)
                .heightIn(max = room)
                .floating()
                .verticalScroll(rememberScrollState())
                .padding(Tokens.Space.S1),
        ) {
            content()
        }
    }
}

internal class BelowAnchor(private val gap: Int, private val centred: Boolean = false) : PopupPositionProvider {
    var room by mutableIntStateOf(Int.MAX_VALUE)

    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
        val besideAButton = anchorBounds.height < windowSize.height / 2
        room = (if (besideAButton) maxOf(windowSize.height - anchorBounds.bottom, anchorBounds.top) else windowSize.height) - 2 * gap
        val fitsRight = anchorBounds.left + popupContentSize.width <= windowSize.width - gap
        val x = when {
            centred -> anchorBounds.center.x - popupContentSize.width / 2
            fitsRight -> anchorBounds.left
            else -> anchorBounds.right - popupContentSize.width
        }
        val fitsBelow = anchorBounds.bottom + gap + popupContentSize.height <= windowSize.height - gap
        val y = if (fitsBelow) anchorBounds.bottom + gap else anchorBounds.top - gap - popupContentSize.height

        return IntOffset(x.coerceIn(gap, maxOf(gap, windowSize.width - popupContentSize.width - gap)), y.coerceAtLeast(gap))
    }
}

internal class BesideAnchor(private val gap: Int) : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
        val fitsRight = anchorBounds.right + gap + popupContentSize.width <= windowSize.width - gap
        val x = if (fitsRight) anchorBounds.right + gap else anchorBounds.left - gap - popupContentSize.width
        val y = if (anchorBounds.center.y < windowSize.height / 2) anchorBounds.top else anchorBounds.bottom - popupContentSize.height

        return IntOffset(x.coerceIn(gap, maxOf(gap, windowSize.width - popupContentSize.width - gap)), y.coerceIn(gap, maxOf(gap, windowSize.height - popupContentSize.height - gap)))
    }
}

@Composable
fun Tooltip(text: String, source: MutableInteractionSource) {
    val colors = MyTheme.colors
    val hovered by source.collectIsHoveredAsState()
    val gap = with(LocalDensity.current) { Tokens.Space.S1.roundToPx() }

    if (hovered) {
        Popup(popupPositionProvider = remember(gap) { BelowAnchor(gap, centred = true) }) {
            Box(
                Modifier
                    .floating()
                    .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
            ) {
                Label(text, style = Tokens.Type.Meta, maxLines = 1)
            }
        }
    }
}

private object ScreenPopup : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset =
        IntOffset.Zero
}

private fun Modifier.dismissOnTap(onDismiss: () -> Unit): Modifier = pointerInput(onDismiss) { detectTapGestures { onDismiss() } }

@Composable
fun BottomSheet(onDismiss: () -> Unit, loading: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val colors = MyTheme.colors
    val reserveHeight = remember { loading }
    val height = if (reserveHeight) Modifier.statusBarsPadding().padding(top = Tokens.Size.Touch).fillMaxHeight() else Modifier
    val dismiss by rememberUpdatedState(onDismiss)
    var swiped by remember { mutableFloatStateOf(0f) }
    val swipeToClose = remember {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                val back = if (available.y < 0f) maxOf(available.y, -swiped) else 0f
                swiped += back

                return Offset(0f, back)
            }

            override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
                val down = maxOf(available.y, 0f)
                swiped += down

                return Offset(0f, down)
            }

            override suspend fun onPreFling(available: Velocity): Velocity {
                if (swiped == 0f) return Velocity.Zero

                if (swiped > SwipeToCloseDistance) {
                    dismiss()
                } else {
                    swiped = 0f
                }

                return available
            }
        }
    }

    Popup(popupPositionProvider = ScreenPopup, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        CompositionLocalProvider(LocalOpenList provides null) {
            Box(
                Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.32f))
                    .dismissOnTap(onDismiss),
                contentAlignment = Alignment.BottomCenter,
            ) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .then(height)
                        .offset { IntOffset(0, swiped.roundToInt()) }
                        .pointerInput(Unit) { detectTapGestures { } }
                        .background(colors.bgRaised, RoundedCornerShape(topStart = Tokens.Radius.Card, topEnd = Tokens.Radius.Card))
                        .navigationBarsPadding()
                        .nestedScroll(swipeToClose)
                        .verticalScrollWithBar()
                        .padding(vertical = Tokens.Space.S2),
                    content = content,
                )
            }
        }
    }
}

@Composable
fun FullScreenSheet(onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    val colors = MyTheme.colors

    Popup(popupPositionProvider = ScreenPopup, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        CompositionLocalProvider(LocalOpenList provides null) {
            Column(Modifier.fillMaxSize().background(colors.bgPanel).statusBarsPadding().navigationBarsPadding(), content = content)
        }
    }
}

@Composable
fun Dialog(onDismiss: () -> Unit, width: Dp = Tokens.Size.Dialog, content: @Composable ColumnScope.() -> Unit) {
    val colors = MyTheme.colors

    if (LocalTouch.current) {
        BottomSheet(onDismiss) {
            Column(Modifier.padding(horizontal = Tokens.Space.S4, vertical = Tokens.Space.S2), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4), content = content)
        }

        return
    }

    val focus = remember { FocusRequester() }

    Popup(popupPositionProvider = ScreenPopup, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        LaunchedEffect(Unit) {
            runCatching { focus.requestFocus() }
        }

        Box(
            Modifier
                .fillMaxSize()
                .background(Color.Black.copy(alpha = 0.35f))
                .dismissOnTap(onDismiss)
                .padding(Tokens.Space.S3),
            contentAlignment = Alignment.TopCenter,
        ) {
            Column(
                Modifier
                    .layout { measurable, constraints ->
                        val placeable = measurable.measure(constraints)
                        val top = minOf((Tokens.Size.DialogTop - Tokens.Space.S3).roundToPx(), constraints.maxHeight - placeable.height).coerceAtLeast(0)

                        layout(placeable.width, minOf(constraints.maxHeight, placeable.height + top)) { placeable.place(0, top) }
                    }
                    .widthIn(max = width)
                    .fillMaxWidth()
                    .focusRequester(focus)
                    .focusable()
                    .onPreviewKeyEvent { event ->
                        val escape = event.type == KeyEventType.KeyDown && event.key == Key.Escape

                        if (escape) {
                            onDismiss()
                        }

                        escape
                    }
                    .pointerInput(Unit) { detectTapGestures { } }
                    .background(colors.bgRaised, FloatShape)
                    .padding(Tokens.Space.S4),
                verticalArrangement = Arrangement.spacedBy(Tokens.Space.S4),
                content = content,
            )
        }
    }
}

@Composable
fun ColumnScope.dialogBody(): Modifier = if (LocalTouch.current) Modifier else Modifier.weight(1f, fill = false).verticalScrollWithBar()

@Composable
fun RenameDialog(title: String, label: String, value: String, onValueChange: (String) -> Unit, onSave: () -> Unit, onDismiss: () -> Unit, failure: String? = null, onDismissFailure: () -> Unit = {}) {
    Dialog(onDismiss) {
        Label(title, Modifier.semantics { heading() }, Tokens.Type.Title)
        TextInput(value, onValueChange, label = label, onSubmit = onSave)

        failure?.let { ErrorBanner(it, onDismiss = onDismissFailure) }

        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2, Alignment.End), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2)) {
            MyButton(onDismiss, text = "Cancel", muted = true)
            MyButton(onSave, text = "Save", variant = ButtonVariant.Outline)
        }
    }
}

@Composable
fun RadioRow(chosen: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, bordered: Boolean = false, content: @Composable RowScope.() -> Unit) {
    val colors = MyTheme.colors
    val outline = if (bordered) Modifier.background(if (chosen) colors.bgSelected else colors.bgPanel, ControlShape) else Modifier

    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = rowHeight())
            .then(outline)
            .pressable(onClick, role = Role.RadioButton, shape = ControlShape, selected = chosen, stateDescription = if (chosen) "Selected" else null)
            .semantics { this.selected = chosen }
            .padding(horizontal = if (bordered) Tokens.Space.S2 else Tokens.Space.S1, vertical = if (bordered) Tokens.Space.S1_5 else 0.dp),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(Tokens.Size.IconMd).controlEdge(Tokens.Size.Hairline, colors.text, CircleShape).padding(Tokens.Space.S0_5).clearAndSetSemantics {}) {
            if (chosen) {
                Box(Modifier.fillMaxSize().background(colors.text, CircleShape))
            }
        }

        content()
    }
}

@Composable
fun MenuItem(label: String, onClick: () -> Unit, checked: Boolean = false, hint: String? = null, leading: MyIcon? = null, meter: Int? = null, trailing: (@Composable () -> Unit)? = null, leadingContent: (@Composable () -> Unit)? = null, description: String? = null, hintContent: (@Composable () -> Unit)? = null, checkSlot: Boolean = false, greyed: Boolean = false, leadingColour: Color? = null, multiple: Boolean = false, danger: Boolean = false, detail: String? = null) {
    val colors = MyTheme.colors

    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = rowHeight())
            .pressable(if (greyed) ({}) else onClick, role = if (multiple) Role.Checkbox else Role.RadioButton, description = description, shape = ControlShape, stateDescription = if (greyed) "Unavailable" else if (checked && !multiple) "Selected" else null)
            .semantics {
                if (multiple) {
                    toggleableState = ToggleableState(checked)
                } else {
                    selected = checked
                }
            }
            .padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leadingContent?.invoke()

        if (leading != null) {
            Icon(leading, leadingColour ?: if (danger) colors.statusFailed else colors.textMuted)
        }

        if (detail != null) {
            Column(Modifier.weight(1f)) {
                Label(label, color = if (greyed) colors.textFaint else colors.text)
                Label(detail, style = Tokens.Type.Meta, color = colors.textMuted)
            }
        } else {
            Label(label, if (multiple) Modifier.weight(1f) else Modifier, color = if (greyed) colors.textFaint else if (danger) colors.statusFailed else colors.text, maxLines = 1, overflow = if (multiple) TextOverflow.Ellipsis else TextOverflow.Visible)
        }

        if (meter != null) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                Box(Modifier.width(Tokens.Size.MenuMeter)) {
                    Meter(meter, hint.orEmpty())
                }
            }
        } else if (hintContent != null) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                hintContent()
            }
        } else if (hint == null && !multiple && detail == null) {
            Box(Modifier.weight(1f))
        }

        if (hint != null) {
            Label(hint, if (meter != null || multiple) Modifier else Modifier.weight(1f), Tokens.Type.Meta.copy(textAlign = TextAlign.End), colors.textMuted, maxLines = 1)
        }

        if (checked) {
            Icon(MyIcon.Check, colors.text)
        } else if (checkSlot || multiple) {
            Spacer(Modifier.size(Tokens.Size.IconMd))
        }

        trailing?.invoke()
    }
}

@Composable
fun MenuLabel(text: String) {
    Label(text, Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), Tokens.Type.Meta, MyTheme.colors.textMuted)
}

@Composable
fun SectionHead(text: String, modifier: Modifier = Modifier, aside: String? = null) {
    Row(
        modifier.fillMaxWidth().height(rowHeight()).padding(horizontal = Tokens.Space.S3),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Label(text, Modifier.weight(1f).semantics { heading() }, Tokens.Type.UiStrong, maxLines = 1)

        if (aside != null) {
            Label(aside, style = Tokens.Type.Meta, color = MyTheme.colors.textMuted, maxLines = 1)
        }
    }
}

@Composable
fun ReconnectingBanner(modifier: Modifier = Modifier) {
    val colors = MyTheme.colors

    Row(
        modifier
            .fillMaxWidth()
            .background(colors.bgPanel)
            .padding(horizontal = Tokens.Space.S3)
            .semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(MyIcon.Working, colors.statusWorking, Tokens.Size.IconSm)
        Label("Reconnecting to the server", Modifier.padding(vertical = Tokens.Space.S1_5), Tokens.Type.Meta, colors.textMuted)
    }
}

@Composable
fun ErrorSummary(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier
            .fillMaxWidth()
            .background(MyTheme.colors.bgFailed, ControlShape)
            .padding(Tokens.Space.S3)
            .semantics { liveRegion = LiveRegionMode.Assertive },
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1),
        content = content,
    )
}

@Composable
fun ErrorBanner(message: String, onDismiss: (() -> Unit)?, modifier: Modifier = Modifier, detail: String? = null, actions: (@Composable RowScope.() -> Unit)? = null) {
    val colors = MyTheme.colors

    Column(
        modifier
            .fillMaxWidth()
            .background(colors.bgFailed, ControlShape)
            .padding(start = Tokens.Space.S3, top = Tokens.Space.S1, end = Tokens.Space.S1, bottom = Tokens.Space.S2)
            .semantics {
                contentDescription = "Error: $message${detail?.let { ". $it" }.orEmpty()}"
                liveRegion = LiveRegionMode.Polite
            },
        verticalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2), verticalAlignment = Alignment.Top) {
            Icon(MyIcon.Failed, colors.statusFailed, Tokens.Size.IconSm, Modifier.padding(top = Tokens.Space.S1))
            Column(Modifier.weight(1f).padding(top = Tokens.Space.S0_5), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S0_5)) {
                Label(message, style = Tokens.Type.Meta)
                detail?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted) }
            }

            if (onDismiss != null) {
                MyButton(onDismiss, icon = MyIcon.Close, description = "Dismiss", size = ButtonSize.Sm, muted = true)
            }
        }

        if (actions != null) {
            Row(Modifier.padding(start = Tokens.Size.IconSm + Tokens.Space.S2), horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S1_5), content = actions)
        }
    }
}

@Composable
fun CopyableCode(text: String, label: String, onCopy: (String) -> Unit, modifier: Modifier = Modifier, description: String = "Copy the ${label.lowercase()} command") {
    val colors = MyTheme.colors

    Row(
        modifier
            .fillMaxWidth()
            .background(colors.bgPanel, ControlShape)
            .padding(start = Tokens.Space.S3, top = Tokens.Space.S1_5, end = Tokens.Space.S1, bottom = Tokens.Space.S1_5),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Label(text, Modifier.weight(1f).horizontalScroll(rememberScrollState()), Tokens.Type.Code)
        MyButton({ onCopy(text) }, text = "Copy", icon = MyIcon.Copy, description = description, size = ButtonSize.Sm, muted = true)
    }
}
