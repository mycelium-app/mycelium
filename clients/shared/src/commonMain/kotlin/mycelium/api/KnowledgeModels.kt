package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

const val PagesCollection = "pages"

const val InstructionsCollection = "instructions"

@Serializable
data class KnowledgePageRef(
    val id: String,
    @SerialName("parent_id") val parentId: String? = null,
    val title: String,
    val position: Int = 0,
    @SerialName("edited_at") val editedAt: String? = null,
)

@Serializable
data class KnowledgeCollection(
    val id: String,
    val name: String,
    val kind: String = PagesCollection,
    val restricted: Boolean = false,
    @SerialName("group_ids") val groupIds: List<String> = emptyList(),
    val position: Int = 0,
    val pages: List<KnowledgePageRef> = emptyList(),
)

@Serializable
data class CreateKnowledgeCollectionRequest(val name: String)

@Serializable
data class PatchKnowledgeCollectionRequest(
    val name: String? = null,
    val restricted: Boolean? = null,
    @SerialName("group_ids") val groupIds: List<String>? = null,
)

@Serializable
data class KnowledgeProposal(
    val id: String,
    @SerialName("author_name") val authorName: String,
    @SerialName("created_at") val createdAt: String,
    val reason: String = "",
    val quote: String? = null,
    @SerialName("old_text") val oldText: String,
    @SerialName("new_text") val newText: String,
    @SerialName("out_of_date") val outOfDate: Boolean = false,
)

@Serializable
data class KnowledgePage(
    val id: String,
    @SerialName("collection_id") val collectionId: String,
    @SerialName("parent_id") val parentId: String? = null,
    val title: String,
    val body: String = "",
    @SerialName("edited_by") val editedBy: String? = null,
    @SerialName("edited_at") val editedAt: String? = null,
    val proposals: List<KnowledgeProposal> = emptyList(),
)

@Serializable
data class CreateKnowledgePageRequest(
    @SerialName("collection_id") val collectionId: String,
    @SerialName("parent_id") val parentId: String? = null,
    val title: String,
)

@Serializable
data class PatchKnowledgePageRequest(
    val title: String? = null,
    val body: String? = null,
    @SerialName("base_edited_at") val baseEditedAt: String? = null,
)

@Serializable
data class SaveInstructionsPageRequest(val body: String, val base: String)

object KnowledgeKinds {
    const val Everything = "everything"
    const val Pages = "pages"
    const val Artefacts = "artefacts"
    const val Memories = "memories"
}

@Serializable
data class KnowledgeHit(
    val kind: String,
    val id: String,
    val title: String,
    @SerialName("collection_id") val collectionId: String? = null,
    @SerialName("collection_name") val collectionName: String? = null,
    val path: List<String> = emptyList(),
    @SerialName("snippet_html") val snippetHtml: String = "",
    @SerialName("edited_at") val editedAt: String? = null,
)

@Serializable
data class KnowledgeSearchResults(val results: List<KnowledgeHit> = emptyList(), val total: Int = 0)
