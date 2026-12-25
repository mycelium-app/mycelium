package mycelium.api

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
data class ModelProvider(
    val id: String,
    val kind: String,
    val name: String,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("key_hint") val keyHint: String? = null,
    @SerialName("has_admin_key") val hasAdminKey: Boolean = false,
    @SerialName("admin_key_hint") val adminKeyHint: String? = null,
    val models: List<String> = emptyList(),
    @SerialName("default_model") val defaultModel: String? = null,
    @SerialName("created_at") val createdAt: String,
    @SerialName("model_class") val modelClass: String = "cloud",
    @SerialName("hosted_in_eu") val hostedInEu: Boolean = false,
    @SerialName("speech_model") val speechModel: String? = null,
    @SerialName("speech_to_text_models") val speechToTextModels: List<String> = emptyList(),
    @SerialName("used_by_opencode") val usedByOpencode: Boolean = false,
)

@Serializable
data class ChooseOpencodeProvidersRequest(@SerialName("provider_ids") val providerIds: List<String>)

@Serializable
data class Transcription(val text: String)

@Serializable
data class CreateModelProviderRequest(
    val kind: String,
    val name: String,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
    @SerialName("admin_key") val adminKey: String? = null,
)

@Serializable
data class UpdateModelProviderRequest(
    val name: String? = null,
    @SerialName("model_class") val modelClass: String? = null,
    @SerialName("hosted_in_eu") val hostedInEu: Boolean? = null,
    @SerialName("admin_key") val adminKey: String? = null,
    @SerialName("api_key") val apiKey: String? = null,
)

@Serializable
data class CreateChatRequest(
    @SerialName("provider_id") val providerId: String? = null,
    val model: String? = null,
    val prompt: String? = null,
    @SerialName("parent_id") val parentId: String? = null,
    val agent: String? = null,
    val account: String? = null,
    @SerialName("node_id") val nodeId: String? = null,
    @SerialName("client_id") val clientId: String? = null,
    val routing: String? = null,
)
