package mycelium.desktop

import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import mycelium.state.ShortcutReach
import org.freedesktop.dbus.DBusPath
import org.freedesktop.dbus.Struct
import org.freedesktop.dbus.annotations.DBusInterfaceName
import org.freedesktop.dbus.annotations.DBusMemberName
import org.freedesktop.dbus.annotations.Position
import org.freedesktop.dbus.connections.impl.DBusConnection
import org.freedesktop.dbus.connections.impl.DBusConnectionBuilder
import org.freedesktop.dbus.interfaces.DBusInterface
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

@JvmSuppressWildcards
@DBusInterfaceName("org.freedesktop.portal.Request")
internal interface PortalRequest : DBusInterface {
    @JvmSuppressWildcards
    @DBusMemberName("Response")
    class Response(path: String, val response: UInt32, val results: Map<String, Variant<*>>) : DBusSignal(path, response, results)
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

internal class DesktopPortal(private val onReportShortcut: () -> Unit) {
    private val connection: DBusConnection? by lazy { runCatching { DBusConnectionBuilder.forSessionBus().build() }.getOrNull() }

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
        val bus = connection ?: return ShortcutReach.FocusOnly

        return runCatching {
            val portal = bus.getRemoteObject(PortalBus, PortalPath, PortalGlobalShortcuts::class.java, true)

            session?.let { open -> runCatching { bus.getRemoteObject(PortalBus, open, PortalSession::class.java, true).close() } }
            session = null

            val created = request(bus, SessionMinutes) { token -> portal.createSession(mapOf("handle_token" to Variant(token), "session_handle_token" to Variant(newToken()))) } ?: return ShortcutReach.Refused
            val opened = created["session_handle"]?.value?.toString() ?: return ShortcutReach.FocusOnly
            val shortcut = PortalShortcut(ReportShortcutId, mapOf("description" to Variant(description), "preferred_trigger" to Variant(trigger)))
            val bound = runCatching { request(bus, BindMinutes) { token -> portal.bindShortcuts(DBusPath(opened), listOf(shortcut), "", mapOf("handle_token" to Variant(token))) } }.getOrNull()

            session = opened

            if (bound != null) ShortcutReach.Everywhere else ShortcutReach.Refused
        }.getOrDefault(ShortcutReach.FocusOnly)
    }

    fun screenshot(): String? {
        val bus = connection ?: return null

        return runCatching {
            val portal = bus.getRemoteObject(PortalBus, PortalPath, PortalScreenshot::class.java, true)
            val taken = request(bus, ScreenshotMinutes) { token -> portal.screenshot("", mapOf("handle_token" to Variant(token), "interactive" to Variant(false))) }

            taken?.get("uri")?.value?.toString()
        }.getOrNull()
    }

    private fun request(bus: DBusConnection, minutes: Long, call: (String) -> DBusPath): Map<String, Variant<*>>? {
        val token = newToken()
        val sender = bus.uniqueName.removePrefix(":").replace('.', '_')
        val expected = "$PortalPath/request/$sender/$token"
        val answer = CompletableFuture<Map<String, Variant<*>>?>()
        val listening = bus.addSigHandler(PortalRequest.Response::class.java) { signal ->
            if (signal.path == expected) {
                answer.complete(if (signal.response.toInt() == Granted) signal.results else null)
            }
        }

        try {
            call(token)

            return answer.get(minutes, TimeUnit.MINUTES)
        } finally {
            listening.close()
        }
    }

    private fun newToken(): String = "mycelium_" + UUID.randomUUID().toString().replace("-", "")
}
