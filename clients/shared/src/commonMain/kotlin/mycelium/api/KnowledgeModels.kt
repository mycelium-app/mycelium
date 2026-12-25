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
data class SaveInstructionsPageRequest(val body: String, val base: String)
