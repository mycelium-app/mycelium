package mycelium.desktop

import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.toAwtImage
import androidx.compose.ui.graphics.toComposeImageBitmap
import java.awt.GraphicsEnvironment
import java.awt.MouseInfo
import java.awt.Rectangle
import java.awt.Robot
import java.awt.event.KeyEvent
import java.awt.image.BufferedImage
import java.io.ByteArrayOutputStream
import java.io.File
import java.net.URI
import java.util.concurrent.atomic.AtomicBoolean
import javax.imageio.ImageIO
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import mycelium.state.ClientNote
import mycelium.state.KeyCombo
import mycelium.state.ShortcutReach
import mycelium.ui.ScreenCapture

private const val PortalStepsKept = 32

internal fun KeyCombo.awtKeyCode(): Int = if (key.startsWith("F") && key.length > 1) KeyEvent.VK_F1 + key.drop(1).toInt() - 1 else key[0].code

internal fun KeyCombo.matches(event: KeyEvent): Boolean =
    event.id == KeyEvent.KEY_PRESSED && event.keyCode == awtKeyCode() && event.isControlDown == ctrl && event.isAltDown == alt && event.isShiftDown == shift && event.isMetaDown == meta

internal class ScreenShot(val capture: ScreenCapture, val bounds: Rectangle?)

internal class ScreenReporter(
    private var shortcut: KeyCombo,
    private val inBackground: (() -> Unit) -> Unit = { Thread(it).start() },
    private val grab: () -> Pair<BufferedImage, Rectangle?>? = ::grabScreen,
) {
    private val shownShot = MutableStateFlow<ScreenShot?>(null)

    private val reach = MutableStateFlow(ShortcutReach.Asking)

    private val capturing = AtomicBoolean(false)

    private val portalSteps = MutableSharedFlow<ClientNote>(replay = PortalStepsKept)

    private val portal: DesktopPortal? by lazy { if (isLinux) DesktopPortal(::pressed) { step, detail -> portalSteps.tryEmit(ClientNote("shortcut", step, detail)) } else null }

    val shot: StateFlow<ScreenShot?> = shownShot

    val reached: StateFlow<ShortcutReach> = reach

    val steps: SharedFlow<ClientNote> = portalSteps

    fun bind(combo: KeyCombo) {
        shortcut = combo
        reach.value = ShortcutReach.Asking
        inBackground {
            reach.value = portal?.bindReportShortcut(combo.portalTrigger, "Report from anywhere") ?: ShortcutReach.FocusOnly
        }
    }

    fun handles(event: KeyEvent): Boolean {
        if (!shortcut.matches(event)) {
            return false
        }

        pressed()

        return true
    }

    fun pressed() {
        if (shownShot.value != null || !capturing.compareAndSet(false, true)) {
            return
        }

        inBackground {
            try {
                val grabbed = portalShot() ?: grab()

                shownShot.value = grabbed?.let { (image, bounds) -> ScreenShot(ScreenCapture(image.toComposeImageBitmap(), ::encodePng), bounds) }
            } finally {
                capturing.set(false)
            }
        }
    }

    fun close() {
        shownShot.value = null
    }

    private fun portalShot(): Pair<BufferedImage, Rectangle?>? {
        if (!onWayland) {
            return null
        }

        val uri = portal?.screenshot() ?: return null
        val image = runCatching { ImageIO.read(File(URI(uri))) }.getOrNull() ?: return null

        return image to null
    }
}

private val isLinux = System.getProperty("os.name").orEmpty().startsWith("Linux")

private val onWayland = System.getenv("XDG_SESSION_TYPE") == "wayland" || System.getenv("WAYLAND_DISPLAY") != null

private fun grabScreen(): Pair<BufferedImage, Rectangle?>? = runCatching {
    val pointer = MouseInfo.getPointerInfo()?.location
    val screens = GraphicsEnvironment.getLocalGraphicsEnvironment().screenDevices
    val screen = screens.firstOrNull { pointer != null && it.defaultConfiguration.bounds.contains(pointer) } ?: screens.first()
    val bounds = screen.defaultConfiguration.bounds

    Robot(screen).createScreenCapture(bounds) to bounds
}.getOrNull()

internal fun encodePng(image: ImageBitmap): ByteArray = ByteArrayOutputStream().also { ImageIO.write(image.toAwtImage(), "png", it) }.toByteArray()
