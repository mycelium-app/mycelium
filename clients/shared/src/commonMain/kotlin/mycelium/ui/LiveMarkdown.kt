package mycelium.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.sp
import mycelium.state.HeadingLine
import mycelium.state.ListLine
import mycelium.state.RuleLine

data class MarkdownInk(val muted: Color, val faint: Color, val code: Color, val mono: FontFamily)

data class LiveLink(val shown: IntRange, val source: IntRange, val url: String, val editing: Boolean)

class LiveMarkdown(val shown: AnnotatedString, val links: List<LiveLink>, private val toShown: IntArray, private val toSource: IntArray) : OffsetMapping {
    override fun originalToTransformed(offset: Int): Int = toShown[offset]

    override fun transformedToOriginal(offset: Int): Int = toSource[offset]
}

private const val BulletIndent = "  "

internal fun shownListMarker(indent: String, marker: String): String =
    BulletIndent.repeat(indent.length) + BulletIndent + (if (marker.first().isDigit()) marker else "•") + BulletIndent

private const val Fence = "```"

private val HeadingSizes = listOf(22.sp, 18.sp, 16.sp)

private val Strong = SpanStyle(fontWeight = FontWeight.SemiBold)

private class LiveMarkdownWriter(private val source: String, private val ink: MarkdownInk) {
    private val shown = AnnotatedString.Builder()
    private val toShown = IntArray(source.length + 1)
    private val toSource = mutableListOf<Int>()
    private val links = mutableListOf<LiveLink>()
    private val code = SpanStyle(color = ink.code, fontFamily = ink.mono, fontSize = Tokens.Type.Code.fontSize)
    private val markStyle = SpanStyle(color = ink.faint, fontFamily = ink.mono, fontWeight = FontWeight.Normal)

    fun finished(): LiveMarkdown {
        toShown[source.length] = shown.length

        return LiveMarkdown(shown.toAnnotatedString(), links, toShown, (toSource + source.length).toIntArray())
    }

    fun keep(from: Int, to: Int) {
        for (offset in from until to) {
            toShown[offset] = shown.length
            toSource += offset
            shown.append(source[offset])
        }
    }

    private fun styled(style: SpanStyle, write: () -> Unit) {
        val start = shown.length

        write()

        if (shown.length > start) {
            shown.addStyle(style, start, shown.length)
        }
    }

    private fun mark(from: Int, to: Int, editing: Boolean) {
        if (editing) {
            styled(markStyle) { keep(from, to) }
        } else {
            replace(from, to, "")
        }
    }

    private fun replace(from: Int, to: Int, text: String) {
        for (offset in from until to) {
            toShown[offset] = shown.length
        }

        repeat(text.length) { toSource += from }
        shown.append(text)
    }

    fun codeLine(from: Int, to: Int) = styled(code) { keep(from, to) }

    fun fence(from: Int, to: Int, editing: Boolean) = mark(from, to, editing)

    fun line(line: String, at: Int, editing: Boolean) {
        val end = at + line.length
        val heading = HeadingLine.matchEntire(line)
        val item = ListLine.matchEntire(line)
        val quoted = line.trimStart().startsWith(">")

        when {
            heading != null -> {
                val textAt = end - heading.groupValues[2].length
                val size = HeadingSizes.getOrElse(heading.groupValues[1].length - 1) { Tokens.Type.Prose.fontSize }

                styled(SpanStyle(fontSize = size)) {
                    mark(at, textAt, editing)
                    styled(Strong) { inline(heading.groupValues[2], textAt, editing) }
                }
            }
            RuleLine.matches(line) -> styled(SpanStyle(color = ink.faint)) { keep(at, end) }
            line.trimStart().startsWith("|") -> codeLine(at, end)
            item != null -> {
                val (indent, marker, text) = item.destructured
                val textAt = end - text.length

                if (editing) {
                    mark(at, textAt, true)
                } else {
                    styled(SpanStyle(color = ink.muted)) { replace(at, textAt, shownListMarker(indent, marker)) }
                }

                inline(text, textAt, editing)
            }
            quoted -> {
                val text = line.trimStart().removePrefix(">").removePrefix(" ")

                mark(at, end - text.length, editing)
                styled(SpanStyle(color = ink.muted)) { inline(text, end - text.length, editing) }
            }
            else -> inline(line, at, editing)
        }
    }

    fun inline(text: String, at: Int, editing: Boolean) {
        var index = 0

        while (index < text.length) {
            val previous = if (index == 0) ' ' else text[index - 1]
            val image = InlineImage.matchAt(text, index)
            val link = InlineLink.matchAt(text, index)
            val bare = if (previous.isLetterOrDigit()) null else BareUrl.matchAt(text, index)

            if (text[index] == '\\' && index + 1 < text.length && !text[index + 1].isLetterOrDigit()) {
                mark(at + index, at + index + 1, editing)
                keep(at + index + 1, at + index + 2)
                index += 2
                continue
            }

            val found = image ?: link

            if (found != null) {
                val opening = if (image != null) 2 else 1
                val label = found.groupValues[1]

                linked(at + index, at + index + found.value.length, found.groupValues[2], editing) {
                    mark(at + index, at + index + opening, editing)
                    inline(label, at + index + opening, editing)
                    mark(at + index + opening + label.length, at + index + found.value.length, editing)
                }

                index += found.value.length
                continue
            }

            if (bare != null) {
                val url = bare.groupValues[1].ifEmpty { bare.value.trimEnd { it in UrlTrailing } }
                val opening = if (bare.groupValues[1].isEmpty()) 0 else 1
                val length = url.length + opening * 2

                linked(at + index, at + index + length, url, editing) {
                    mark(at + index, at + index + opening, editing)
                    keep(at + index + opening, at + index + opening + url.length)
                    mark(at + index + opening + url.length, at + index + length, editing)
                }

                index += length
                continue
            }

            val marker = InlineMarkers.firstOrNull { text.startsWith(it, index) }
            val close = if (marker == null) -1 else closingMarker(text, marker, index, previous)

            if (marker == null || close < 0) {
                keep(at + index, at + index + 1)
                index++
                continue
            }

            val opens = index + marker.length

            mark(at + index, at + opens, editing)

            when (marker) {
                "`" -> codeLine(at + opens, at + close)
                "~~" -> styled(SpanStyle(textDecoration = TextDecoration.LineThrough)) { inline(text.substring(opens, close), at + opens, editing) }
                "*", "_" -> styled(SpanStyle(fontStyle = FontStyle.Italic)) { inline(text.substring(opens, close), at + opens, editing) }
                "***" -> styled(Strong.copy(fontStyle = FontStyle.Italic)) { inline(text.substring(opens, close), at + opens, editing) }
                "^", "~" -> styled(SpanStyle(fontSize = Tokens.Type.MetaSmall.fontSize)) { inline(text.substring(opens, close), at + opens, editing) }
                else -> styled(Strong) { inline(text.substring(opens, close), at + opens, editing) }
            }

            mark(at + close, at + close + marker.length, editing)
            index = close + marker.length
        }
    }

    private fun linked(from: Int, to: Int, url: String, editing: Boolean, write: () -> Unit) {
        val start = shown.length

        styled(if (editing) SpanStyle() else SpanStyle(textDecoration = TextDecoration.Underline), write)
        links += LiveLink(start until shown.length, from until to, url, editing)
    }
}

fun liveMarkdown(source: String, editedLine: Int?, ink: MarkdownInk): LiveMarkdown {
    val writer = LiveMarkdownWriter(source, ink)
    var at = 0
    var fenced = false

    source.split('\n').forEachIndexed { index, line ->
        val end = at + line.length
        val editing = index == editedLine

        if (line.trimStart().startsWith(Fence)) {
            writer.fence(at, end, editing)
            fenced = !fenced
        } else if (fenced) {
            writer.codeLine(at, end)
        } else {
            writer.line(line, at, editing)
        }

        if (end < source.length) {
            writer.keep(end, end + 1)
        }

        at = end + 1
    }

    return writer.finished()
}

private const val MarkOpens = "<mark>"

private const val MarkCloses = "</mark>"

private val SnippetToken = Regex("$MarkOpens|$MarkCloses|&(?:amp|lt|gt|quot|#39|#x27);")

private val SnippetEntities = mapOf("&amp;" to "&", "&lt;" to "<", "&gt;" to ">", "&quot;" to "\"", "&#39;" to "'", "&#x27;" to "'")

fun searchSnippet(html: String, ink: MarkdownInk, found: SpanStyle): AnnotatedString {
    val text = StringBuilder()
    val marks = mutableListOf<IntRange>()
    var opened: Int? = null
    var index = 0

    for (token in SnippetToken.findAll(html)) {
        text.append(html, index, token.range.first)

        when (token.value) {
            MarkOpens -> opened = text.length
            MarkCloses -> {
                opened?.let { marks += it until text.length }
                opened = null
            }
            else -> text.append(SnippetEntities.getValue(token.value))
        }

        index = token.range.last + 1
    }

    text.append(html, index, html.length)

    val plain = text.toString().replace('\n', ' ')
    val writer = LiveMarkdownWriter(plain, ink)

    writer.inline(plain, 0, editing = false)

    val live = writer.finished()

    return AnnotatedString.Builder(live.shown).apply {
        for (mark in marks) {
            val from = live.originalToTransformed(mark.first)
            val to = live.originalToTransformed(mark.last + 1)

            if (to > from) {
                addStyle(found, from, to)
            }
        }
    }.toAnnotatedString()
}
