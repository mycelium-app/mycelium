package mycelium.state

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import mycelium.api.ApiException
import mycelium.api.CreateKnowledgePageRequest
import mycelium.api.KnowledgeCollection
import mycelium.api.KnowledgeKinds
import mycelium.api.KnowledgePage
import mycelium.api.KnowledgePageRef
import mycelium.api.KnowledgeSearchResults
import mycelium.api.MyceliumApi
import mycelium.api.PatchKnowledgeCollectionRequest
import mycelium.api.PatchKnowledgePageRequest
import mycelium.api.newClientId
import kotlin.time.Duration.Companion.milliseconds

const val UntitledPage = "Untitled"

const val PageLinkPrefix = "page:"

const val KnowledgeSearchPage = 50

private const val PendingCollection = "pending-collection-"

private const val EditedElsewhereCode = "edited_elsewhere"

private const val NotFoundStatus = 404

private val PageSaveDelay = 600.milliseconds

enum class PageSave { Saving, Refused, EditedElsewhere }

data class KnowledgeSearch(val query: String = "", val kind: String = KnowledgeKinds.Everything, val collectionId: String? = null)

data class KnowledgeState(
    val collections: List<KnowledgeCollection>? = null,
    val refused: Boolean = false,
    val pages: Map<String, KnowledgePage> = emptyMap(),
    val saves: Map<String, PageSave> = emptyMap(),
    val expanded: Set<String> = emptySet(),
    val search: KnowledgeSearch = KnowledgeSearch(),
    val revision: Int = 0,
)

data class PageRow(val page: KnowledgePageRef, val depth: Int, val hasChildren: Boolean)

fun shownPageTitle(title: String): String = title.ifBlank { UntitledPage }

fun KnowledgeState.titleOf(page: KnowledgePageRef): String = shownPageTitle(if (page.id in saves) pages[page.id]?.title ?: page.title else page.title)

fun collectionInGroup(collection: KnowledgeCollection, filter: String): Boolean =
    !collection.restricted || collection.groupIds.any { inGroup(it, filter) } || (collection.groupIds.isEmpty() && groupChoiceOf(filter) == AllGroups)

fun pageRows(collection: KnowledgeCollection, expanded: Set<String>): List<PageRow> {
    val known = collection.pages.mapTo(mutableSetOf()) { it.id }
    val children = collection.pages.sortedBy { it.position }.groupBy { page -> page.parentId?.takeIf { it in known } }
    val rows = mutableListOf<PageRow>()

    fun add(parent: String?, depth: Int) {
        for (page in children[parent].orEmpty()) {
            val hasChildren = page.id in children

            rows += PageRow(page, depth, hasChildren)

            if (hasChildren && page.id in expanded) {
                add(page.id, depth + 1)
            }
        }
    }

    add(null, 0)

    return rows
}

fun pageAncestors(collection: KnowledgeCollection, pageId: String): List<KnowledgePageRef> {
    val byId = collection.pages.associateBy { it.id }
    val ancestors = mutableListOf<KnowledgePageRef>()
    var parent = byId[pageId]?.parentId?.let(byId::get)

    while (parent != null && parent !in ancestors) {
        ancestors.add(0, parent)
        parent = parent.parentId?.let(byId::get)
    }

    return ancestors
}

private fun withoutPage(collection: KnowledgeCollection, pageId: String): KnowledgeCollection =
    collection.copy(pages = collection.pages.filterNot { page -> page.id == pageId || pageAncestors(collection, page.id).any { it.id == pageId } })

private fun newer(left: String?, right: String?): Boolean {
    val leftAt = left?.let(::instantOrNull) ?: return false
    val rightAt = right?.let(::instantOrNull) ?: return true

    return leftAt > rightAt
}

class KnowledgeStore(private val api: MyceliumApi, private val scope: CoroutineScope, private val rowActions: RowActions) {
    private val mutableState = MutableStateFlow(KnowledgeState())
    val state: StateFlow<KnowledgeState> = mutableState.asStateFlow()
    private val waiting = MutableStateFlow<Map<String, Job>>(emptyMap())
    private val sending = MutableStateFlow<Set<String>>(emptySet())

    suspend fun refresh() {
        try {
            val listed = api.knowledgeCollections()

            mutableState.update { current -> current.copy(collections = listed + current.collections.orEmpty().filter { it.id.startsWith(PendingCollection) }, refused = false) }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            mutableState.update { it.copy(refused = true) }
        }
    }

    fun changed(pageId: String?) {
        if (mutableState.value.collections == null && pageId !in mutableState.value.pages) {
            return
        }

        scope.launch {
            refresh()

            if (pageId != null && pageId in mutableState.value.pages) {
                attemptPage(pageId)
            }

            mutableState.update { it.copy(revision = it.revision + 1) }
        }
    }

    fun toggle(id: String) {
        mutableState.update { it.copy(expanded = if (id in it.expanded) it.expanded - id else it.expanded + id) }
    }

    fun reveal(pageId: String) {
        mutableState.update { current ->
            val collection = current.collections?.firstOrNull { it.pages.any { page -> page.id == pageId } } ?: return

            current.copy(expanded = current.expanded + collection.id + pageAncestors(collection, pageId).map { it.id })
        }
    }

    fun lookFor(search: KnowledgeSearch) {
        mutableState.update { it.copy(search = search) }
    }

    suspend fun find(search: KnowledgeSearch, offset: Int = 0): KnowledgeSearchResults = api.searchKnowledge(search.query.trim(), search.kind, search.collectionId, KnowledgeSearchPage, offset)

    fun createCollection(name: String, restricted: Boolean, groupIds: List<String>) {
        val key = PendingCollection + newClientId()
        val shown = KnowledgeCollection(key, name, restricted = restricted, groupIds = groupIds, position = Int.MAX_VALUE)

        collectionAction(RowVerb.Create, shown, { it + shown }, { collections -> collections.filterNot { it.id == key } }) {
            val created = api.createKnowledgeCollection(name)

            replaceCollections { collections -> collections.filterNot { it.id == key || it.id == created.id } + created }
            mutableState.update { it.copy(expanded = it.expanded + created.id) }

            if (restricted) {
                updateCollection(created, name, restricted, groupIds)
            }
        }
    }

    fun updateCollection(collection: KnowledgeCollection, name: String, restricted: Boolean, groupIds: List<String>) {
        val edited = { shown: KnowledgeCollection -> shown.copy(name = name, restricted = restricted, groupIds = groupIds) }
        val original = { shown: KnowledgeCollection -> shown.copy(name = collection.name, restricted = collection.restricted, groupIds = collection.groupIds) }

        collectionAction(RowVerb.Update, collection, { shown -> shown.map { if (it.id == collection.id) edited(it) else it } }, { shown -> shown.map { if (it.id == collection.id) original(it) else it } }) {
            api.patchKnowledgeCollection(collection.id, PatchKnowledgeCollectionRequest(name, restricted, groupIds))
        }
    }

    fun deleteCollection(collection: KnowledgeCollection) {
        collectionAction(RowVerb.Delete, collection, { shown -> shown.filterNot { it.id == collection.id } }, { shown -> (shown.filterNot { it.id == collection.id } + collection).sortedBy { it.position } }) {
            api.deleteKnowledgeCollection(collection.id)
        }
    }

    suspend fun loadPage(id: String) {
        val page = api.knowledgePage(id)

        mutableState.update { current -> if (id in current.saves || newer(current.pages[id]?.editedAt, page.editedAt)) current else current.copy(pages = current.pages + (id to page)) }
    }

    fun createPage(collectionId: String, parentId: String?, onCreated: (String) -> Unit) {
        rowActions.run(RowVerb.Create, mapOf(newClientId() to UntitledPage), noun = "page") {
            val created = api.createKnowledgePage(CreateKnowledgePageRequest(collectionId, parentId, UntitledPage))

            mutableState.update { it.copy(pages = it.pages + (created.id to created), expanded = it.expanded + listOfNotNull(collectionId, parentId)) }
            refresh()
            onCreated(created.id)
        }
    }

    fun editPage(id: String, title: String? = null, body: String? = null) {
        mutableState.update { current ->
            val page = current.pages[id] ?: return

            current.copy(pages = current.pages + (id to page.copy(title = title ?: page.title, body = body ?: page.body)), saves = if (current.saves[id] == PageSave.EditedElsewhere) current.saves else current.saves + (id to PageSave.Saving))
        }

        if (mutableState.value.saves[id] != PageSave.EditedElsewhere) {
            saveSoon(id)
        }
    }

    fun keepMine(id: String) {
        rowActions.run(RowVerb.Update, mapOf(id to pageTitle(id)), noun = "page") {
            val latest = api.knowledgePage(id)

            mutableState.update { current ->
                val mine = current.pages[id] ?: latest

                current.copy(pages = current.pages + (id to mine.copy(editedAt = latest.editedAt)))
            }

            sendPage(id)
        }
    }

    fun takeTheirs(id: String) {
        rowActions.run(RowVerb.Open, mapOf(id to pageTitle(id)), noun = "page") {
            val latest = api.knowledgePage(id)

            mutableState.update { it.copy(pages = it.pages + (id to latest), saves = it.saves - id) }
        }
    }

    fun savePage(id: String) {
        rowActions.run(RowVerb.Update, mapOf(id to pageTitle(id)), noun = "page") { sendPage(it) }
    }

    fun deletePage(id: String) {
        val before = mutableState.value
        val collection = before.collections?.firstOrNull { it.pages.any { page -> page.id == id } } ?: return

        waiting.getAndUpdate { it - id }[id]?.cancel()
        rowActions.run(RowVerb.Delete, mapOf(id to pageTitle(id)), noun = "page") {
            replaceCollections { collections -> collections.map { if (it.id == collection.id) withoutPage(it, id) else it } }

            try {
                api.deleteKnowledgePage(id)
                mutableState.update { it.copy(pages = it.pages - id, saves = it.saves - id) }
            } catch (failure: Exception) {
                replaceCollections { collections -> collections.map { if (it.id == collection.id) it.copy(pages = collection.pages) else it } }

                throw failure
            }
        }
    }

    private fun collectionAction(verb: RowVerb, collection: KnowledgeCollection, apply: (List<KnowledgeCollection>) -> List<KnowledgeCollection>, undo: (List<KnowledgeCollection>) -> List<KnowledgeCollection>, request: suspend () -> Unit) {
        rowActions.run(verb, mapOf(collection.id to collection.name), noun = "collection") {
            replaceCollections(apply)

            try {
                request()
            } catch (failure: Exception) {
                replaceCollections(undo)

                throw failure
            }
        }
    }

    private fun replaceCollections(change: (List<KnowledgeCollection>) -> List<KnowledgeCollection>) {
        mutableState.update { it.copy(collections = change(it.collections.orEmpty())) }
    }

    private fun saveSoon(id: String) {
        val job = scope.launch(start = CoroutineStart.LAZY) {
            delay(PageSaveDelay)
            savePage(id)
        }

        waiting.getAndUpdate { it + (id to job) }[id]?.cancel()
        job.start()
    }

    private suspend fun sendPage(id: String) {
        val sent = mutableState.value.pages[id] ?: return

        if (id in sending.getAndUpdate { it + id }) {
            return
        }

        mutableState.update { it.copy(saves = it.saves + (id to PageSave.Saving)) }

        try {
            val saved = api.patchKnowledgePage(id, PatchKnowledgePageRequest(shownPageTitle(sent.title), sent.body, sent.editedAt))
            var typedSince = false

            mutableState.update { current ->
                val shown = current.pages[id] ?: sent
                typedSince = shown.title != sent.title || shown.body != sent.body

                current.copy(
                    pages = current.pages + (id to shown.copy(editedAt = saved.editedAt, editedBy = saved.editedBy)),
                    saves = if (typedSince) current.saves else current.saves - id,
                    collections = current.collections?.map { collection -> collection.copy(pages = collection.pages.map { if (it.id == id) it.copy(title = saved.title, editedAt = saved.editedAt) else it }) },
                )
            }

            if (typedSince) {
                saveSoon(id)
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            val elsewhere = (failure as? ApiException)?.code == EditedElsewhereCode

            mutableState.update { it.copy(saves = it.saves + (id to if (elsewhere) PageSave.EditedElsewhere else PageSave.Refused)) }

            if (!elsewhere) {
                throw failure
            }
        } finally {
            sending.update { it - id }
        }
    }

    private suspend fun attemptPage(id: String) {
        try {
            loadPage(id)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            if ((failure as? ApiException)?.status == NotFoundStatus) {
                mutableState.update { if (id in it.saves) it else it.copy(pages = it.pages - id) }
            }
        }
    }

    private fun pageTitle(id: String): String {
        val current = mutableState.value
        val listed = current.collections.orEmpty().firstNotNullOfOrNull { collection -> collection.pages.firstOrNull { it.id == id } }

        return shownPageTitle(current.pages[id]?.title ?: listed?.title.orEmpty())
    }
}
