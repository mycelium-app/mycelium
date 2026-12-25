package mycelium.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextInputSelection
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.rightClick
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextRange
import io.ktor.http.HttpStatusCode
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import mycelium.api.Me
import mycelium.api.MyceliumApi
import mycelium.api.StreamMessage
import mycelium.state.Store
import mycelium.ui.LocalClock
import mycelium.ui.LocalTouch
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.After
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlin.time.Clock
import kotlin.time.Instant

private const val SlopGroup = """{"id":"g-slop","name":"Slop","created_at":"2026-10-01T10:00:00Z"}"""
private const val InfraGroup = """{"id":"g-infra","name":"Infrastructure","created_at":"2026-10-02T10:00:00Z"}"""
private const val PersonalGroup = """{"id":"g-home","name":"Personal","created_at":"2026-10-03T10:00:00Z"}"""

private const val SwarmGroups = """{"agents":[],"subagents":[],"edges":[],"groups":[{"id":"g-slop","name":"Slop"},{"id":"g-infra","name":"Infrastructure"},{"id":"g-home","name":"Personal"}]}"""

private const val EditedAt = "2026-12-25T22:58:00Z"

private fun pageRef(id: String, title: String, position: Int, parent: String? = null) =
    """{"id":"$id",${parent?.let { "\"parent_id\":\"$it\"," }.orEmpty()}"title":"$title","position":$position,"edited_at":"$EditedAt"}"""

private fun collection(id: String, name: String, position: Int, groups: List<String> = emptyList(), pages: List<String> = emptyList(), kind: String = "pages") =
    """{"id":"$id","name":"$name","kind":"$kind","restricted":${groups.isNotEmpty()},"group_ids":[${groups.joinToString(",") { "\"$it\"" }}],"position":$position,"pages":[${pages.joinToString(",")}]}"""

private val Collections = listOf(
    collection("k-hand", "Handbook", 0),
    collection("k-orion", "Orion", 1, listOf("g-slop"), listOf(pageRef("p-rel", "Releasing", 0), pageRef("p-arch", "Architecture", 1), pageRef("p-android", "Android", 2), pageRef("p-cache", "Build cache", 0, parent = "p-android"), pageRef("p-fail", "Known failures", 3))),
    collection("k-play", "Agent playbooks", 2, listOf("g-slop", "g-infra")),
    collection("k-meet", "Cons and meets", 3, listOf("g-slop")),
    collection("k-lab", "Homelab", 4, listOf("g-infra")),
    collection("instructions", "Instructions", 5, pages = listOf(pageRef("global", "Global", 0)), kind = "instructions"),
    collection("k-well", "Wellness", 6, listOf("g-home")),
).joinToString(prefix = "[", postfix = "]")

private const val ReleasingText = "Every release is one tag on main. CI builds and publishes; nothing waits on a test job.\\n\\n## Tag\\n\\n- Merge every ready part; leave out anything stuck.\\n- Bump the version in every manifest, then tag `v0.34.N`.\\n- Push the tag only. Nothing is pushed between releases.\\n\\n## After publishing\\n\\n- All 21 release files are on the release page.\\n- The control plane and the three `:latest` images report the new version.\\n- Post one line to the feed.\\n\\n## Known failures\\n\\nThe Gradle daemon dies at the 5 GB cap after a full client run. Rerun the failed task alone. See [Android](page:p-android)."

private fun page(id: String, title: String, body: String, editedAt: String = EditedAt, by: String = "Mycelium owner") =
    """{"id":"$id","collection_id":"k-orion","title":"$title","body":"$body","edited_by":"$by","edited_at":"$editedAt"}"""

private fun hit(kind: String, id: String, title: String, path: List<String>, snippet: String, editedAt: String, collection: String? = null) =
    """{"kind":"$kind","id":"$id","title":"$title",${collection?.let { "\"collection_id\":\"$it\",\"collection_name\":\"${path.first()}\"," }.orEmpty()}"path":[${path.joinToString(",") { "\"$it\"" }}],"snippet_html":"$snippet","edited_at":"$editedAt"}"""

private val Results = listOf(
    hit("page", "p-rel", "Releasing", listOf("Orion"), "The <mark>Gradle</mark> <mark>daemon</mark> dies at the 5 GB cap after a full client run. Rerun the failed task alone.", EditedAt, "k-orion"),
    hit("page", "p-cache", "Build cache", listOf("Orion", "Android"), "Stop the <mark>Gradle</mark> <mark>daemon</mark> when a batch is done: `./gradlew --stop`. Cap workers at 4.", "2026-12-22T10:00:00Z", "k-orion"),
    hit("page", "p-builds", "Builds on the willow node", listOf("Agent playbooks"), "Every build runs through `heavy`. A <mark>Gradle</mark> <mark>daemon</mark> left running holds 2 GB until it times out.", "2026-12-17T10:00:00Z", "k-play"),
    hit("memory", "m1", "Memory", listOf("Memories", "Slop"), "Gradle at the 5 GB cap: the <mark>daemon</mark> dying is the cap, not a failing test.", "2026-12-12T10:00:00Z"),
).joinToString(prefix = """{"results":[""", postfix = """],"total":4}""")

private const val MineArtefact = """{"id":"a1","owner":"u","kind":"page","title":"Planning board","slug":"a1","public":false,"latest_version":1,"created_at":"2026-10-22T09:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""
private const val PublicArtefact = """{"id":"a2","owner":"other","kind":"page","title":"Harbour map","slug":"a2","public":true,"latest_version":1,"created_at":"2026-10-22T09:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private const val Workspace = """{"id":"w1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Fix the harbour build","status":"review","created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z"}"""

private object LateOnChristmas : Clock {
    override fun now(): Instant = Instant.parse("2026-12-25T23:10:00Z")
}

@OptIn(ExperimentalTestApi::class)
class KnowledgeTest {
    @get:Rule
    val scopes = TestScopes()

    private val planes = mutableListOf<FakeControlPlane>()
    private val requests = CopyOnWriteArrayList<Pair<String, String>>()
    private val uris = CopyOnWriteArrayList<String>()

    @Volatile
    private var releasing = page("p-rel", "Releasing", ReleasingText)

    @Volatile
    private var refusal: Pair<HttpStatusCode, String>? = null

    @After
    fun closePlanes() = planes.forEach(FakeControlPlane::close)

    private fun knowledgeStore(): Store {
        val plane = FakeControlPlane(uris = uris) { method, path, body ->
            requests += "$method ${path.removePrefix("/api/v1")}" to body

            when {
                method != "GET" && path.contains("/knowledge/") && refusal != null -> refusal!!
                path.endsWith("/knowledge/collections") && method == "POST" -> HttpStatusCode.Created to collection("k-new", "Atlas notes", 7)
                path.endsWith("/knowledge/collections") -> HttpStatusCode.OK to Collections
                path.contains("/knowledge/collections/") -> HttpStatusCode.OK to collection("k-hand", "Handbook", 0)
                path.endsWith("/knowledge/search") -> HttpStatusCode.OK to Results
                path.endsWith("/knowledge/pages") -> HttpStatusCode.Created to page("p-new", "Untitled", "")
                path.endsWith("/pages/p-rel") && method == "PATCH" -> HttpStatusCode.OK to page("p-rel", "Releasing", "", "2026-12-25T23:09:00Z", "Sam")
                path.endsWith("/pages/p-rel") -> HttpStatusCode.OK to releasing
                path.endsWith("/pages/p-android") -> HttpStatusCode.OK to page("p-android", "Android", "Cap workers at 4.")
                path.contains("/knowledge/pages/") -> HttpStatusCode.OK to page(path.substringAfterLast('/'), "Untitled", "")
                path.endsWith("/experiments") -> HttpStatusCode.OK to EnabledExperiments
                path.endsWith("/swarm") -> HttpStatusCode.OK to SwarmGroups
                path.endsWith("/groups") -> HttpStatusCode.OK to "[$SlopGroup,$InfraGroup,$PersonalGroup]"
                path.endsWith("/artifacts") -> HttpStatusCode.OK to "[$MineArtefact,$PublicArtefact]"
                path.endsWith("/conversations") -> HttpStatusCode.OK to "[$Workspace]"
                path.endsWith("/events") || path.endsWith("/queue") || path.endsWith("/nodes") -> HttpStatusCode.OK to "[]"
                path.substringAfterLast("/") in ListEndpoints -> HttpStatusCode.OK to "[]"
                else -> HttpStatusCode.OK to "{}"
            }
        }
        val store = Store(MyceliumApi(plane.baseUrl, "token"), scopes.create())

        planes += plane
        runBlocking { store.refresh() }
        store.start()

        return store
    }

    private fun show(route: Route, width: Int = 1280, then: ComposeUiTest.(Store) -> Unit) = runDesktopComposeUiTest(width = width, height = if (width < 600) 800 else 900) {
        val store = knowledgeStore()
        val platform = SwarmPlatform()

        setContent {
            CompositionLocalProvider(LocalTouch provides (width < 600), LocalClock provides LateOnChristmas) {
                MyceliumTheme(true) { Shell(store, platform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = route) }
            }
        }
        waitUntil(timeoutMillis = 5_000) { store.state.value.connected }
        then(store)
    }

    private fun ComposeUiTest.awaitText(text: String) = waitUntil("\"$text\" shows", 5_000) { onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.awaitDescription(text: String) = waitUntil("\"$text\" shows", 5_000) { onAllNodesWithContentDescription(text).fetchSemanticsNodes().isNotEmpty() }

    private fun ComposeUiTest.shown(text: String) = onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()

    private fun releasingSource() = releasing.substringAfter("\"body\":\"").substringBefore("\",\"edited_by\"").replace("\\n", "\n")

    private fun ComposeUiTest.pageText(): String = onNodeWithContentDescription("Page text").fetchSemanticsNode().config.getOrNull(SemanticsProperties.EditableText)?.text.orEmpty()

    private fun onReleasing(width: Int = 1280, then: ComposeUiTest.(Store) -> Unit) = show(Route.KnowledgePage("p-rel"), width) { store ->
        awaitDescription("Page text")
        waitUntil(timeoutMillis = 5_000) { store.knowledge.state.value.collections != null }
        then(store)
    }

    private fun sent(start: String) = requests.filter { it.first.startsWith(start) }

    private fun ComposeUiTest.openAccess(row: String) {
        awaitDescription(row)
        onNodeWithContentDescription(row).performMouseInput { rightClick() }
        onNodeWithText("Access").performClick()
        awaitText("Who can read and edit")
    }

    @Test
    fun theSidebarOpensCollectionsAndPages() = show(Route.Artifacts()) {
        awaitDescription("Orion, Slop")
        assertFalse(shown("Releasing"), "a closed collection lists no pages")

        onNodeWithContentDescription("Orion, Slop").performClick()
        awaitText("Known failures")
        assertFalse(shown("Build cache"), "a closed page lists nothing inside it")

        onNodeWithContentDescription("Android").performClick()
        awaitDescription("Page title")
        awaitText("Cap workers at 4.")
        awaitDescription("Build cache")
        onNodeWithContentDescription("Android").assertIsSelected()
    }

    @Test
    fun theInstructionsCollectionOpensItsPagesOnTheirOwnRoute() = show(Route.Artifacts()) {
        awaitDescription("Instructions")
        onNodeWithContentDescription("Instructions").performClick()
        awaitDescription("Global")
        onNodeWithContentDescription("Global").performClick()

        waitUntil(timeoutMillis = 5_000) { sent("GET /knowledge/pages/instructions:global").isNotEmpty() }
        assertFalse(shown("New artefact"))
    }

    @Test
    fun theSidebarFiltersTheArtefactsAndListsNoConversations() = show(Route.Artifacts()) {
        awaitText("Harbour map")
        awaitDescription("Yours")
        assertFalse(shown("Fix the harbour build"))
        assertFalse(shown("Conversations"))

        onNodeWithContentDescription("Yours").performClick()
        waitUntil(timeoutMillis = 5_000) { !shown("Harbour map") }
        assertTrue(shown("Planning board"))

        onNodeWithContentDescription("Public").performClick()
        awaitText("Harbour map")
        assertFalse(shown("Planning board"))
    }

    @Test
    fun theGroupPickerKeepsTheGroupsCollectionsAndTheOpenOnes() = show(Route.Artifacts()) {
        awaitDescription("Homelab, Infrastructure")
        onNodeWithText("All groups").performClick()
        onAllNodesWithText("Personal").onLast().performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithContentDescription("Homelab, Infrastructure").fetchSemanticsNodes().isEmpty() }
        onNodeWithContentDescription("Wellness, Personal").assertExists()
        onNodeWithContentDescription("Handbook").assertExists()
    }

    @Test
    fun typingOnAPageSavesItWithoutAButton() = onReleasing {
        assertTrue(shown("Saved"))
        onNodeWithContentDescription("Page text").performTextInputSelection(TextRange(0))
        onNodeWithContentDescription("Page text").performTextInput("Tag first. ")

        assertTrue(shown("Saving"))
        assertTrue(pageText().startsWith("Tag first. Every release"), "the typing shows at once")
        awaitText("Saved")

        val (_, body) = sent("PATCH /knowledge/pages/p-rel").single()

        assertTrue(body.contains("Tag first. Every release is one tag on main."), body)
        assertTrue(body.contains("\"base_edited_at\":\"$EditedAt\""), body)
        awaitText("Edited 23:09 UTC by Sam")
    }

    @Test
    fun renamingAPageRenamesItInTheSidebar() = onReleasing {
        onNodeWithContentDescription("Page title").performTextClearance()
        onNodeWithContentDescription("Page title").performTextInput("Shipping")

        awaitDescription("Shipping")
        waitUntil(timeoutMillis = 5_000) { sent("PATCH /knowledge/pages/p-rel").any { it.second.contains("\"title\":\"Shipping\"") } }
    }

    @Test
    fun marksShowOnlyOnTheLineBeingEdited() = onReleasing {
        assertFalse(pageText().contains("##"))
        assertFalse(pageText().contains("`"))

        onNodeWithContentDescription("Page text").performTextInputSelection(TextRange(releasingSource().indexOf("Tag\n") + 3))
        waitForIdle()
        assertEquals(1, Regex("## ").findAll(pageText()).count(), pageText())
        assertTrue(pageText().contains("## Tag"))
        assertFalse(pageText().contains("`"))
    }

    @Test
    fun aRefusedSaveKeepsTheTypingAndTriesAgain() = onReleasing {
        refusal = HttpStatusCode.InternalServerError to """{"error":"internal","message":"The server had a problem."}"""
        onNodeWithContentDescription("Page text").performTextInputSelection(TextRange(0))
        onNodeWithContentDescription("Page text").performTextInput("Kept. ")
        awaitText("Could not save Releasing.")
        assertTrue(shown("Not saved"))
        assertTrue(pageText().startsWith("Kept. "))

        refusal = null
        onNodeWithText("Try again").performClick()
        awaitText("Saved")
        assertTrue(sent("PATCH /knowledge/pages/p-rel").last().second.contains("Kept. Every release"))
    }

    @Test
    fun aPageEditedElsewhereAsksWhichVersionToKeep() = onReleasing {
        refusal = HttpStatusCode.Conflict to """{"error":"edited_elsewhere","message":"This page was edited elsewhere."}"""
        onNodeWithContentDescription("Page text").performTextInputSelection(TextRange(0))
        onNodeWithContentDescription("Page text").performTextInput("Mine. ")
        awaitText("This page was edited elsewhere while you were typing.")
        assertTrue(pageText().startsWith("Mine. "))

        refusal = null
        releasing = page("p-rel", "Releasing", "Theirs.", "2026-12-25T23:05:00Z", "Harbour owner")
        onNodeWithText("Keep mine").performClick()
        awaitText("Saved")

        val last = sent("PATCH /knowledge/pages/p-rel").last().second

        assertTrue(last.contains("Mine. ") && last.contains("\"base_edited_at\":\"2026-12-25T23:05:00Z\""), last)
    }

    @Test
    fun anotherAgentsEditShowsOnTheOpenPage() = onReleasing { store ->
        releasing = page("p-rel", "Releasing", "Rewritten by an agent.", "2026-12-25T23:05:00Z", "Harbour owner")
        store.receive(StreamMessage.KnowledgeChanged("k-orion", "p-rel"))

        awaitText("Rewritten by an agent.")
        awaitText("Edited 23:05 UTC by Harbour owner")
    }

    @Test
    fun aLinkOnAPageOpensTheOtherPage() = onReleasing {
        val field = onNodeWithContentDescription("Page text")
        val layouts = mutableListOf<TextLayoutResult>()

        field.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)

        val at = layouts.single().getBoundingBox(pageText().indexOf("Android") + 2).center

        field.performMouseInput { click(at) }
        awaitText("Cap workers at 4.")
    }

    @Test
    fun aNewPageOpensReadyToName() = show(Route.Artifacts()) {
        awaitDescription("Handbook")
        onNodeWithContentDescription("Handbook").performClick()
        awaitDescription("New page in Handbook")
        onNodeWithContentDescription("New page in Handbook").performClick()

        awaitDescription("Page title")
        assertTrue(sent("POST /knowledge/pages").single().second.contains("\"collection_id\":\"k-hand\""))
    }

    @Test
    fun searchShowsHighlightedResultsWithTheirPlaceAndOpensOne() = show(Route.Artifacts()) {
        awaitText("Search")
        onAllNodesWithText("Search")[0].performClick()
        awaitDescription("Search pages, artefacts and memories")
        onNodeWithContentDescription("Search pages, artefacts and memories").performTextInput("gradle daemon")
        awaitText("The Gradle daemon dies")

        val passage = onNodeWithText("The Gradle daemon dies", substring = true, useUnmergedTree = true).fetchSemanticsNode().config[SemanticsProperties.Text].single()
        val marked = passage.spanStyles.filter { it.item.background.alpha > 0f }.map { passage.text.substring(it.start, it.end) }

        assertEquals(listOf("Gradle", "daemon"), marked)
        onNodeWithText("Orion / Android", useUnmergedTree = true).assertExists()
        onNodeWithText("Memories · Slop", useUnmergedTree = true).assertExists()
        assertTrue(uris.any { it.contains("/knowledge/search") && it.contains("q=gradle") && it.contains("kind=everything") })

        onNode(hasText("Memories") and isSelectable()).performClick()
        waitUntil(timeoutMillis = 5_000) { uris.any { it.contains("kind=memories") } }

        onNodeWithContentDescription("Collection: All collections").performClick()
        onAllNodesWithText("Homelab").onLast().performClick()
        waitUntil(timeoutMillis = 5_000) { uris.any { it.contains("kind=pages") && it.contains("collection=k-lab") } }

        waitForIdle()
        onNodeWithContentDescription("Search pages, artefacts and memories").assertIsFocused()
        onNodeWithContentDescription("Search pages, artefacts and memories").performKeyInput { pressKey(Key.Enter) }
        awaitDescription("Page text")
    }

    @Test
    fun accessLimitsACollectionToTheTickedGroups() = show(Route.Artifacts()) {
        openAccess("Handbook")
        onNode(hasText("Everyone") and isSelectable()).assertIsSelected()
        onNode(hasText("Only these groups") and isSelectable()).performClick()
        onNodeWithText("Save").performClick()
        onNodeWithText("Choose a group, or choose Everyone").assertExists()

        onNode(hasText("Infrastructure") and isToggleable()).performClick()
        onNode(hasText("Infrastructure") and isToggleable()).assertIsOn()
        onNodeWithText("Save").performClick()

        awaitDescription("Handbook, Infrastructure")
        waitUntil(timeoutMillis = 5_000) { sent("PATCH /knowledge/collections/k-hand").isNotEmpty() }
        assertEquals("""{"name":"Handbook","restricted":true,"group_ids":["g-infra"]}""", sent("PATCH /knowledge/collections/k-hand").single().second)
    }

    @Test
    fun aRefusedAccessChangeGoesBack() = show(Route.Artifacts()) {
        refusal = HttpStatusCode.InternalServerError to """{"error":"internal","message":"The server had a problem."}"""
        openAccess("Agent playbooks, Slop, Infrastructure")
        onNode(hasText("Everyone") and isSelectable()).performClick()
        onNodeWithText("Save").performClick()

        awaitText("Could not save Agent playbooks.")
        onNodeWithContentDescription("Agent playbooks, Slop, Infrastructure").assertExists()
    }

    @Test
    fun theAccessDialogStartsFromTheCollectionItIsOpenedOn() = show(Route.Artifacts()) {
        openAccess("Cons and meets, Slop")
        onNodeWithContentDescription("Name").performTextInput("Changed ")
        onNode(hasText("Personal") and isToggleable()).performClick()
        onNodeWithText("Cancel").performClick()

        openAccess("Homelab, Infrastructure")
        assertEquals("Homelab", onNodeWithContentDescription("Name").fetchSemanticsNode().config[SemanticsProperties.EditableText].text)
        onNode(hasText("Infrastructure") and isToggleable()).assertIsOn()
        onNode(hasText("Slop") and isToggleable()).assertIsOff()
        onNode(hasText("Personal") and isToggleable()).assertIsOff()
    }

    @Test
    fun aNewCollectionNeedsANameAndShowsInTheSidebar() = show(Route.Artifacts()) {
        awaitDescription("Handbook")
        onNodeWithText("New collection").performClick()
        onNodeWithText("Save").performClick()
        onNodeWithText("Enter a name for the collection").assertExists()

        onNodeWithContentDescription("Name. Error: Enter a name for the collection").performTextInput("Atlas notes")
        onNodeWithText("Save").performClick()

        awaitDescription("Atlas notes")
        waitUntil(timeoutMillis = 5_000) { sent("POST /knowledge/collections").isNotEmpty() }
        assertEquals("""{"name":"Atlas notes"}""", sent("POST /knowledge/collections").single().second)
    }

    private fun renderPage(width: Int) = onReleasing(width) { store ->
        waitUntil(timeoutMillis = 5_000) { store.state.value.swarm != null }
        onNodeWithContentDescription("Page text").performTextInputSelection(TextRange(releasingSource().indexOf("Tag\n") + 3))
        awaitText("Orion")
        saveShot("206-knowledge-page-$width")
    }

    @Test
    fun thePageAtDesktopWidth() = renderPage(1280)

    @Test
    fun thePageAtPhoneWidth() = renderPage(360)

    @Test
    fun theSidebarAtPhoneWidth() = onReleasing(360) { store ->
        waitUntil(timeoutMillis = 5_000) { store.state.value.swarm != null }
        openDrawer()
        awaitDescription("Homelab, Infrastructure")
        saveShot("206-knowledge-sidebar-360")
    }

    private fun renderSearch(width: Int) = show(Route.KnowledgeSearch, width) { store ->
        onNodeWithContentDescription("Search pages, artefacts and memories").performTextInput("gradle daemon")
        awaitText("The Gradle daemon dies")
        waitUntil(timeoutMillis = 5_000) { store.state.value.swarm != null }
        saveShot("206-knowledge-search-$width")
    }

    @Test
    fun theSearchAtDesktopWidth() = renderSearch(1280)

    @Test
    fun theSearchAtPhoneWidth() = renderSearch(360)

    private fun ComposeUiTest.openDrawer() {
        onNodeWithContentDescription("Artefacts sections").performClick()
        waitForIdle()
    }

    private fun renderAccess(width: Int) = show(Route.Artifacts(), width) { store ->
        if (width < 600) {
            openDrawer()
        }

        waitUntil(timeoutMillis = 5_000) { store.state.value.swarm != null }
        openAccess("Agent playbooks, Slop, Infrastructure")
        saveShot("206-knowledge-access-$width")
    }

    @Test
    fun theAccessDialogAtDesktopWidth() = renderAccess(1280)

    @Test
    fun theAccessDialogAtPhoneWidth() = renderAccess(360)
}
