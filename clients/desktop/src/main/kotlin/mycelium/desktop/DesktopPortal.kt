package mycelium.desktop

import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import mycelium.state.ShortcutReach
import org.freedesktop.dbus.DBusPath
import org.freedesktop.dbus.Struct
import org.freedesktop.dbus.annotations.DBusInterfaceName
import org.freedesktop.dbus.annotations.DBusMemberName
import org.freedesktop.dbus.annotations.Position
import org.freedesktop.dbus.connections.impl.DBusConnection
import org.freedesktop.dbus.connections.impl.DBusConnectionBuilder
import org.freedesktop.dbus.exceptions.DBusExecutionException
import org.freedesktop.dbus.interfaces.DBusInterface
import org.freedesktop.dbus.interfaces.Properties
import org.freedesktop.dbus.messages.DBusSignal
import org.freedesktop.dbus.types.UInt32
import org.freedesktop.dbus.types.UInt64
import org.freedesktop.dbus.types.Variant

private const val PortalBus = "org.freedesktop.portal.Desktop"
private const val PortalPath = "/org/freedesktop/portal/desktop"
private const val ReportShortcutId = "report-from-anywhere"
private const val SessionMinutes = 1L
private const val BindMinutes = 5L
private const val ScreenshotMinutes = 2L
private const val Granted = 0
private const val Cancelled = 1
private const val AppId = "app.mycelium.desktop"
private const val GlobalShortcutsInterface = "org.freedesktop.portal.GlobalShortcuts"
private val MissingPortal = setOf("org.freedesktop.DBus.Error.ServiceUnknown", "org.freedesktop.DBus.Error.UnknownMethod", "org.freedesktop.DBus.Error.UnknownInterface", "org.freedesktop.DBus.Error.UnknownObject")

@JvmSuppressWildcards
@DBusInterfaceName("org.freedesktop.portal.Request")
internal interface PortalRequest : DBusInterface {
    @JvmSuppressWildcards
    @DBusMemberName("Response")
    class Response(path: String, val response: UInt32, val results: Map<String, Variant<*>>) : DBusSignal(path, response, results)
}

@JvmSuppressWildcards
@DBusInterfaceName("org.freedesktop.host.portal.Registry")
internal interface PortalRegistry : DBusInterface {
    @DBusMemberName("Register")
    fun register(appId: String, options: Map<String, Variant<*>>)
}

@JvmSuppressWildcards
@DBusInterfaceName("org.freedesktop.portal.Session")
internal interface PortalSession : DBusInterface {
    @DBusMemberName("Close")
    fun close()
}

@JvmSuppressWildcards
internal class PortalShortcut(@field:Position(0) val id: String, @field:Position(1) val options: Map<String, Variant<*>>) : Struct()

@JvmSuppressWildcards
@DBusInterfaceName("org.freedesktop.portal.GlobalShortcuts")
internal interface PortalGlobalShortcuts : DBusInterface {
    @DBusMemberName("CreateSession")
    fun createSession(options: Map<String, Variant<*>>): DBusPath

    @DBusMemberName("BindShortcuts")
    fun bindShortcuts(session: DBusPath, shortcuts: List<PortalShortcut>, parentWindow: String, options: Map<String, Variant<*>>): DBusPath

    @JvmSuppressWildcards
    @DBusMemberName("Activated")
    class Activated(path: String, val session: DBusPath, val shortcutId: String, val timestamp: UInt64, val options: Map<String, Variant<*>>) : DBusSignal(path, session, shortcutId, timestamp, options)
}

@JvmSuppressWildcards
@DBusInterfaceName("org.freedesktop.portal.Screenshot")
internal interface PortalScreenshot : DBusInterface {
    @DBusMemberName("Screenshot")
    fun screenshot(parentWindow: String, options: Map<String, Variant<*>>): DBusPath
}

internal sealed interface PortalAnswer {
    data class Answered(val code: Int, val results: Map<String, Any?>) : PortalAnswer

    data class Errored(val name: String) : PortalAnswer

    data object Silent : PortalAnswer
}

internal fun shortcutReachOf(created: PortalAnswer, bound: PortalAnswer?): ShortcutReach {
    if (sessionOf(created) == null) {
        return unanswered(created) ?: ShortcutReach.Failed
    }

    val binding = bound ?: return ShortcutReach.Failed
    val granted = (binding as? PortalAnswer.Answered)?.results?.get("shortcuts") as? List<*>

    return unanswered(binding) ?: if (granted?.isEmpty() == true) ShortcutReach.Refused else ShortcutReach.Everywhere
}

private fun unanswered(answer: PortalAnswer): ShortcutReach? = when (answer) {
    is PortalAnswer.Answered -> when (answer.code) {
        Granted -> null
        Cancelled -> ShortcutReach.Refused
        else -> ShortcutReach.Failed
    }

    is PortalAnswer.Errored -> if (answer.name in MissingPortal) ShortcutReach.FocusOnly else ShortcutReach.Failed
    PortalAnswer.Silent -> ShortcutReach.Failed
}

private fun sessionOf(created: PortalAnswer): String? = (created as? PortalAnswer.Answered)?.takeIf { it.code == Granted }?.results?.get("session_handle")?.toString()

internal class DesktopPortal(private val onReportShortcut: () -> Unit, private val record: (String, Map<String, Any?>) -> Unit = { _, _ -> }) {
    private val connection: DBusConnection? by lazy {
        runCatching { DBusConnectionBuilder.forSessionBus().build() }.getOrNull()?.also { bus ->
            val registered = runCatching { bus.getRemoteObject(PortalBus, PortalPath, PortalRegistry::class.java, true).register(AppId, emptyMap()) }
            record("registered app id", mapOf("app_id" to AppId, "error" to registered.exceptionOrNull()?.let(::errorName)))
        }
    }

    private var session: String? = null

    init {
        connection?.let { bus ->
            runCatching {
                bus.addSigHandler(PortalGlobalShortcuts.Activated::class.java) { signal ->
                    if (signal.shortcutId == ReportShortcutId && signal.session.path == session) {
                        onReportShortcut()
                    }
                }
            }
        }
    }

    fun bindReportShortcut(trigger: String, description: String): ShortcutReach {
        val bus = connection ?: return ShortcutReach.FocusOnly.also { record("no session bus", emptyMap()) }
        val version = runCatching { bus.getRemoteObject(PortalBus, PortalPath, Properties::class.java, true).Get<Any>(GlobalShortcutsInterface, "version") }
        record("portal version", mapOf("version" to version.getOrNull(), "error" to version.exceptionOrNull()?.let(::errorName)))

        session?.let { open -> runCatching { bus.getRemoteObject(PortalBus, open, PortalSession::class.java, true).close() } }
        session = null

        val portal = runCatching { bus.getRemoteObject(PortalBus, PortalPath, PortalGlobalShortcuts::class.java, true) }.getOrElse { failure ->
            return shortcutReachOf(PortalAnswer.Errored(errorName(failure)), null)
        }
        val created = ask(bus, "CreateSession", SessionMinutes) { token -> portal.createSession(mapOf("handle_token" to Variant(token), "session_handle_token" to Variant(newToken()))) }
        val opened = sessionOf(created) ?: return shortcutReachOf(created, null)
        val shortcut = PortalShortcut(ReportShortcutId, mapOf("description" to Variant(description), "preferred_trigger" to Variant(trigger)))
        val bound = ask(bus, "BindShortcuts", BindMinutes) { token -> portal.bindShortcuts(DBusPath(opened), listOf(shortcut), "", mapOf("handle_token" to Variant(token))) }

        session = opened

        return shortcutReachOf(created, bound)
    }

    fun screenshot(): String? {
        val bus = connection ?: return null

        return runCatching {
            val portal = bus.getRemoteObject(PortalBus, PortalPath, PortalScreenshot::class.java, true)
            val taken = ask(bus, "Screenshot", ScreenshotMinutes) { token -> portal.screenshot("", mapOf("handle_token" to Variant(token), "interactive" to Variant(false))) }

            (taken as? PortalAnswer.Answered)?.takeIf { it.code == Granted }?.results?.get("uri")?.toString()
        }.getOrNull()
    }

    private fun ask(bus: DBusConnection, step: String, minutes: Long, call: (String) -> DBusPath): PortalAnswer {
        val token = newToken()
        val sender = bus.uniqueName.removePrefix(":").replace('.', '_')
        val expected = "$PortalPath/request/$sender/$token"
        val answer = CompletableFuture<PortalAnswer>()
        val started = System.nanoTime()
        val listening = bus.addSigHandler(PortalRequest.Response::class.java) { signal ->
            if (signal.path == expected) {
                answer.complete(PortalAnswer.Answered(signal.response.toInt(), signal.results.mapValues { (_, value) -> value.value.let { if (it is Array<*>) it.toList() else it } }))
            }
        }

        val answered = try {
            call(token)
            answer.get(minutes, TimeUnit.MINUTES)
        } catch (_: TimeoutException) {
            PortalAnswer.Silent
        } catch (failure: Exception) {
            PortalAnswer.Errored(errorName(failure))
        } finally {
            listening.close()
        }

        record(step, answerDetail(answered) + ("answered_ms" to (System.nanoTime() - started) / 1_000_000))

        return answered
    }

    private fun newToken(): String = "mycelium_" + UUID.randomUUID().toString().replace("-", "")
}

private fun answerDetail(answer: PortalAnswer): Map<String, Any?> = when (answer) {
    is PortalAnswer.Answered -> mapOf("response" to answer.code, "results" to answer.results.keys.sorted().joinToString(","), "shortcuts" to (answer.results["shortcuts"] as? List<*>)?.size)
    is PortalAnswer.Errored -> mapOf("error" to answer.name)
    PortalAnswer.Silent -> mapOf("timed_out" to true)
}

private fun errorName(failure: Throwable): String = (failure as? DBusExecutionException)?.type ?: failure::class.java.name
