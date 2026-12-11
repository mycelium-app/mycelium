package mycelium

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import mycelium.api.MyceliumJson

data class ErrorReporting(val dsn: String, val environment: String, val user: String, val release: String = ClientVersion.removePrefix("v"))

object ErrorScrubber {
    private const val Redacted = "[redacted]"
    private val secretPrefixes = listOf("myc_", "ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "glpat-", "sk-", "xoxb-", "xoxp-")
    private val secretNames = setOf("token", "access_token", "refresh_token", "code", "state", "key", "secret", "password", "authorization", "cookie")
    private val droppedFields = setOf("data", "cookies", "headers", "env", "email", "ip_address", "username")

    fun text(text: String): String {
        var afterBearer = false

        return text.split(' ').joinToString(" ") { word ->
            val followsBearer = afterBearer
            afterBearer = word.equals("bearer", ignoreCase = true)

            if (followsBearer || secretPrefixes.any { word.trimStart { !it.isLetterOrDigit() }.startsWith(it) } || isEmail(word)) {
                Redacted
            } else {
                query(word)
            }
        }
    }

    fun eventJson(event: String): String = MyceliumJson.encodeToString(JsonElement.serializer(), json(MyceliumJson.parseToJsonElement(event)))

    fun json(element: JsonElement): JsonElement = when (element) {
        is JsonObject -> JsonObject(element.filterKeys { it !in droppedFields }.mapValues { (name, value) -> if (name.lowercase() in secretNames) JsonPrimitive(Redacted) else json(value) })
        is JsonArray -> JsonArray(element.map(::json))
        is JsonPrimitive -> if (element.isString) JsonPrimitive(text(element.content)) else element
    }

    private fun isEmail(word: String): Boolean {
        val local = word.substringBefore('@', "").trimStart { !it.isLetterOrDigit() }
        val domain = word.substringAfter('@', "").trimEnd { !it.isLetterOrDigit() }

        return local.isNotEmpty() && local.all { it.isLetterOrDigit() || it in "._%+-" } && '.' in domain && domain.all { it.isLetterOrDigit() || it in ".-" }
    }

    private fun query(word: String): String {
        val address = word.substringBefore('?', "")
        val query = if ('?' in word) word.substringAfter('?') else word
        val pairs = query.split('&').joinToString("&") { pair ->
            val name = pair.substringBefore('=', "")

            if ('=' in pair && name.lowercase() in secretNames) "$name=$Redacted" else pair
        }

        return if ('?' in word) "$address?$pairs" else pairs
    }
}
