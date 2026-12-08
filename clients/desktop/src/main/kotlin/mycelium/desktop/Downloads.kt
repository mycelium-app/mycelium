package mycelium.desktop

import java.io.File
import java.net.HttpURLConnection
import java.net.URI

fun downloadTarget(name: String): File {
    val folder = File(System.getProperty("user.home"), "Downloads").apply { mkdirs() }
    val safe = name.substringAfterLast('/').substringAfterLast('\\').ifBlank { "download" }
    val stem = safe.substringBeforeLast('.', safe)
    val extension = safe.substringAfterLast('.', "").let { if (it.isEmpty() || it == safe) "" else ".$it" }

    return generateSequence(1) { it + 1 }.map { copy -> File(folder, if (copy == 1) safe else "$stem ($copy)$extension") }.first { !it.exists() }
}

fun saveDownload(url: String, name: String, token: String?): File {
    val connection = URI(url).toURL().openConnection() as HttpURLConnection

    if (token != null) {
        connection.setRequestProperty("Authorization", "Bearer $token")
    }

    val target = downloadTarget(name)

    connection.inputStream.use { input -> target.outputStream().use { input.copyTo(it) } }

    return target
}
