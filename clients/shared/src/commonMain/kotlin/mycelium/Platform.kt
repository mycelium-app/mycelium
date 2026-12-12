package mycelium

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.emptyFlow
import mycelium.state.ClientNote
import mycelium.state.KeyCombo
import mycelium.state.PickedFile
import mycelium.state.ShortcutReach
import mycelium.ui.ButtonVariant
import mycelium.ui.Label
import mycelium.ui.MyButton
import mycelium.ui.ScreenCapture
import mycelium.ui.Tokens

const val DefaultEventPageSize = 100

data class Connection(val baseUrl: String, val token: String)

data class PageReading(val script: String, val allowedUrl: (String) -> Boolean, val onRead: (String) -> Unit)

enum class CommandOutcome { Started, NotFound }

data class DeviceInfo(val label: String, val hostname: String, val os: String, val arch: String)

interface Platform {
    val signsInThroughTheBrowser: Boolean

    val readsPages: Boolean get() = false

    val embedsOtherSites: Boolean get() = true

    val originUrl: String?

    val signInCallback: String? get() = null

    val reducedMotion: Boolean get() = false

    val eventPageSize: Int get() = DefaultEventPageSize

    val resumes: Flow<Unit> get() = emptyFlow()

    val clientSession: String? get() = null

    fun reportErrors(reporting: ErrorReporting?) = Unit

    fun loadConnection(): Connection?

    fun saveConnection(connection: Connection?)

    fun device(): DeviceInfo

    fun approveCode(): String?

    fun approveReturnTo(): String? = null

    fun closeWindow() {}

    val opensChatWindows: Boolean get() = false

    val chatWindows: StateFlow<Set<String>> get() = NoChatWindows

    val windowChat: String? get() = null

    fun openChatWindow(id: String, atPointer: Boolean = false) = Unit

    fun focusChatWindow(id: String) = Unit

    fun closeChatWindow(id: String) = Unit

    @Composable
    fun ChatWindows(content: @Composable (String) -> Unit) = Unit

    val reportsScreen: Boolean get() = false

    val reportShortcutReach: StateFlow<ShortcutReach> get() = FocusOnly

    val clientEvents: Flow<ClientNote> get() = emptyFlow()

    fun bindReportShortcut(shortcut: KeyCombo) = Unit

    fun reportScreen() = Unit

    fun bringToFront() = Unit

    @Composable
    fun ScreenReportWindows(toastShown: Boolean, overlay: @Composable (ScreenCapture, close: () -> Unit) -> Unit, toast: @Composable () -> Unit) = Unit

    fun currentPath(): String

    fun navigate(url: String)

    fun openUrl(url: String)

    fun download(url: String, name: String) = openUrl(url)

    fun revealPath(path: String) = Unit

    fun localNodeId(): String? = null

    fun openSignIn(url: String, onCancelled: () -> Unit) = openUrl(url)

    fun forgetRetainedView(key: String) = Unit

    fun copyToClipboard(text: String)

    suspend fun readClipboard(): String? = null

    @Composable
    fun WebContent(url: String, token: String?, modifier: Modifier, reading: PageReading? = null) {
        Column(modifier.fillMaxSize(), Arrangement.spacedBy(Tokens.Space.S3, Alignment.CenterVertically), Alignment.CenterHorizontally) {
            Label("This artefact can't be shown here.")
            MyButton(onClick = { openUrl(url) }, text = "Open in browser", variant = ButtonVariant.Outline)
        }
    }

    val showsLiveView: Boolean get() = false

    @Composable
    fun LiveView(url: String, viewOnly: Boolean, modifier: Modifier, onPointer: () -> Unit, onDisconnected: () -> Unit) {
        Column(modifier.fillMaxSize(), Arrangement.Center, Alignment.CenterHorizontally) {
            Label("The live view is available in the desktop app.")
        }
    }

    val opensIdes: Boolean get() = false

    fun hostname(): String? = null

    fun prepareSshHost(host: String, nodeId: String, token: String): String? = null

    fun runCommand(command: List<String>): CommandOutcome = CommandOutcome.NotFound

    fun timeZone(): String? = null

    fun localDateTime(epochMillis: Long): String? = null

    fun loadPreference(key: String): String? = null

    fun savePreference(key: String, value: String) = Unit

    fun systemAccent(dark: Boolean): Long? = null

    fun pickFiles(onPicked: (List<PickedFile>) -> Unit) = Unit

    fun clipboardFiles(): List<PickedFile> = emptyList()

    fun listenForFiles(listener: ((List<PickedFile>) -> Unit)?) = Unit

    fun windowFocused(): Boolean = false

    fun requestNotificationPermission() = Unit

    fun dictation(): Dictation? = null

    fun audioRecorder(): AudioRecorder? = null

    val opensMicrophoneSettings: Boolean get() = false

    fun notify(title: String, body: String, conversationId: String, sound: Boolean = true) = Unit

    fun chime() = Unit

    fun breakNotification(title: String, body: String) = Unit

    fun listenForNotificationOpens(listener: ((String) -> Unit)?) = Unit
}

private val NoChatWindows: StateFlow<Set<String>> = MutableStateFlow(emptySet())

private val FocusOnly: StateFlow<ShortcutReach> = MutableStateFlow(ShortcutReach.FocusOnly)
