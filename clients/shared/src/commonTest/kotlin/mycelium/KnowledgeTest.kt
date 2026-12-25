package mycelium

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontFamily
import mycelium.api.KnowledgeCollection
import mycelium.api.KnowledgePageRef
import mycelium.state.AllGroups
import mycelium.state.collectionInGroup
import mycelium.state.pageAncestors
import mycelium.state.pageRows
import mycelium.ui.LiveMarkdown
import mycelium.ui.MarkdownInk
import mycelium.ui.liveMarkdown
import mycelium.ui.searchSnippet
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private val Ink = MarkdownInk(Color.Gray, Color.DarkGray, Color.White, FontFamily.Monospace)

private val Tree = KnowledgeCollection(
    "k1",
    "Orion",
    pages = listOf(
        KnowledgePageRef("p2", null, "Second", 1),
        KnowledgePageRef("p1", null, "First", 0),
        KnowledgePageRef("p3", "p1", "Inside", 0),
        KnowledgePageRef("p4", "p3", "Deeper", 0),
        KnowledgePageRef("p5", "gone", "Orphan", 2),
    ),
)

class LiveMarkdownTest {
    private fun live(source: String, editedLine: Int? = null): LiveMarkdown = liveMarkdown(source, editedLine, Ink)

    @Test
    fun marksAreHiddenOnEveryLineButTheEditedOne() {
        val source = "## Tag\nSome **bold** and `code`\n## After"

        assertEquals("Tag\nSome bold and code\nAfter", live(source).shown.text)
        assertEquals("## Tag\nSome bold and code\nAfter", live(source, 0).shown.text)
        assertEquals("Tag\nSome **bold** and `code`\nAfter", live(source, 1).shown.text)
    }

    @Test
    fun bulletsAndLinksAreDrawnWithoutTheirMarkup() {
        val shown = live("- See [Android](page:p2)\n1. Next")

        assertEquals("  •  See Android\n  1.  Next", shown.shown.text)
        assertEquals("page:p2", shown.links.single().url)
        assertEquals("Android", shown.shown.text.substring(shown.links.single().shown))
    }

    @Test
    fun marksInsideACodeBlockStay() {
        assertEquals("\n## not a heading **here**\n\nEnd", live("```sh\n## not a heading **here**\n```\n**End**").shown.text)
    }

    @Test
    fun everyCaretPositionMapsIntoTheShownTextAndBackInOrder() {
        val source = "# Title\n\n- one **two** [three](https://example.com)\n  - `four` \\* _five_\n> quote ~~six~~\n---\n| a | b |\n```\ncode\n```\n**"

        for (edited in listOf(null) + source.lines().indices) {
            val shown = live(source, edited)
            val out = (0..source.length).map(shown::originalToTransformed)
            val back = (0..shown.shown.length).map(shown::transformedToOriginal)

            assertEquals(out.sorted(), out)
            assertEquals(back.sorted(), back)
            assertEquals(shown.shown.length, out.last())
            assertEquals(source.length, back.last())
            assertTrue(out.all { it in 0..shown.shown.length } && back.all { it in 0..source.length })
        }
    }

    @Test
    fun aSearchPassageKeepsItsHighlightsOnTheWordsAndDecodesItsEntities() {
        val found = SpanStyle(background = Color.Yellow)
        val snippet = searchSnippet("Stop the <mark>Gradle</mark> **<mark>daemon</mark>** &lt;now&gt; &amp; `rest`", Ink, found)
        val marked = snippet.spanStyles.filter { it.item == found }.map { snippet.text.substring(it.start, it.end) }

        assertEquals("Stop the Gradle daemon <now> & rest", snippet.text)
        assertEquals(listOf("Gradle", "daemon"), marked)
    }
}

class KnowledgeTreeTest {
    @Test
    fun pagesListInOrderAndOnlyOpenPagesShowWhatIsInside() {
        assertEquals(listOf("First" to 0, "Second" to 0, "Orphan" to 0), pageRows(Tree, emptySet()).map { it.page.title to it.depth })
        assertEquals(listOf("First" to 0, "Inside" to 1, "Deeper" to 2, "Second" to 0, "Orphan" to 0), pageRows(Tree, setOf("p1", "p3")).map { it.page.title to it.depth })
    }

    @Test
    fun aPagesAncestorsRunFromTheTop() = assertEquals(listOf("First", "Inside"), pageAncestors(Tree, "p4").map { it.title })

    @Test
    fun aGroupSeesItsOwnCollectionsAndTheOpenOnes() {
        assertTrue(collectionInGroup(Tree, "g-slop"))
        assertTrue(collectionInGroup(Tree.copy(restricted = true, groupIds = listOf("g-slop")), "g-slop"))
        assertFalse(collectionInGroup(Tree.copy(restricted = true, groupIds = listOf("g-infra")), "g-slop"))
        assertFalse(collectionInGroup(Tree.copy(restricted = true), "g-slop"))
        assertTrue(collectionInGroup(Tree.copy(restricted = true), AllGroups))
    }
}
