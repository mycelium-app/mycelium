package mycelium.desktop

import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.withKeysDown
import javax.swing.JPanel
import java.awt.event.InputEvent
import java.awt.event.KeyEvent
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import mycelium.Platform
import mycelium.state.KeyCombo
import mycelium.state.ReportShortcutPreference
import mycelium.state.ShortcutReach
import mycelium.state.reportShortcut
import mycelium.ui.MyceliumTheme
import mycelium.ui.ShortcutsSettings
import org.junit.Rule

private class ShortcutPlatform(reach: ShortcutReach) : Platform by PlatformStub {
    val preferences = mutableMapOf<String, String>()
    val bound = mutableListOf<KeyCombo>()

    override val reportsScreen = true

    override val reportShortcutReach: StateFlow<ShortcutReach> = MutableStateFlow(reach)

    override fun loadPreference(key: String): String? = preferences[key]

    override fun savePreference(key: String, value: String) {
        preferences[key] = value
    }

    override fun bindReportShortcut(shortcut: KeyCombo) {
        bound += shortcut
    }
}

private fun pressed(code: Int, modifiers: Int) = KeyEvent(JPanel(), KeyEvent.KEY_PRESSED, 0L, modifiers, code, KeyEvent.CHAR_UNDEFINED)

@OptIn(ExperimentalTestApi::class)
class ReportShortcutTest {
    @get:Rule
    val rule = createComposeRule()

    @Test
    fun theShortcutDefaultsToCtrlAltIAndReadsBackWhatWasSaved() {
        assertEquals("Ctrl+Alt+I", reportShortcut(null).label)
        assertEquals(KeyCombo("F8", ctrl = true, shift = true), reportShortcut("Ctrl+Shift+F8"))
        assertEquals(KeyCombo.Default, reportShortcut("Ctrl+Hyper+I"))
        assertNull(KeyCombo.parse("Ctrl+Space"))
    }

    @Test
    fun thePortalIsAskedForTheShortcutInItsOwnTriggerFormat() {
        assertEquals("CTRL+ALT+i", KeyCombo.Default.portalTrigger)
        assertEquals("SHIFT+LOGO+F2", KeyCombo("F2", shift = true, meta = true).portalTrigger)
    }

    @Test
    fun onlyTheExactCombinationOpensTheReportInsideTheApp() {
        val combo = KeyCombo.Default

        assertTrue(combo.matches(pressed(KeyEvent.VK_I, InputEvent.CTRL_DOWN_MASK or InputEvent.ALT_DOWN_MASK)))
        assertFalse(combo.matches(pressed(KeyEvent.VK_I, InputEvent.CTRL_DOWN_MASK)))
        assertFalse(combo.matches(pressed(KeyEvent.VK_I, InputEvent.CTRL_DOWN_MASK or InputEvent.ALT_DOWN_MASK or InputEvent.SHIFT_DOWN_MASK)))
        assertTrue(KeyCombo("F12", ctrl = true).matches(pressed(KeyEvent.VK_F12, InputEvent.CTRL_DOWN_MASK)))
    }

    @Test
    fun pressingTheShortcutAgainWhileTheScreenIsFrozenTakesNoSecondScreenshot() {
        val grabs = mutableListOf<Unit>()
        val reporter = ScreenReporter(KeyCombo.Default, inBackground = { it() }, grab = { grabs += Unit; java.awt.image.BufferedImage(4, 4, java.awt.image.BufferedImage.TYPE_INT_ARGB) to null })

        assertTrue(reporter.handles(pressed(KeyEvent.VK_I, InputEvent.CTRL_DOWN_MASK or InputEvent.ALT_DOWN_MASK)))
        assertTrue(reporter.handles(pressed(KeyEvent.VK_I, InputEvent.CTRL_DOWN_MASK or InputEvent.ALT_DOWN_MASK)))
        assertEquals(1, grabs.size)

        reporter.close()
        reporter.pressed()

        assertEquals(2, grabs.size)
    }

    @Test
    fun changingTheShortcutRecordsTheNextCombinationAndRebindsIt() {
        val platform = ShortcutPlatform(ShortcutReach.Everywhere)
        rule.setContent { MyceliumTheme(true) { ShortcutsSettings(platform) } }

        rule.onNodeWithText("Ctrl+Alt+I").assertExists()
        rule.onNodeWithContentDescription("Change the Report from anywhere shortcut").performClick()
        rule.onNodeWithText("Press the new shortcut").performKeyInput { pressKey(Key.R) }
        rule.onNodeWithText("Hold Ctrl, Alt or Meta with R, so the shortcut does not fire while you type.").assertExists()
        rule.onNodeWithText("Press the new shortcut").performKeyInput { withKeysDown(listOf(Key.CtrlLeft, Key.ShiftLeft)) { pressKey(Key.R) } }

        rule.onNodeWithText("Ctrl+Shift+R").assertExists()
        assertEquals("Ctrl+Shift+R", platform.preferences[ReportShortcutPreference])
        assertEquals(listOf(KeyCombo("R", ctrl = true, shift = true)), platform.bound)

        rule.onNodeWithContentDescription("Reset the shortcut to Ctrl+Alt+I").performClick()

        assertEquals("Ctrl+Alt+I", platform.preferences[ReportShortcutPreference])
    }

    @Test
    fun withoutAGlobalShortcutsPortalTheSettingSaysItOnlyWorksWithMyceliumFocused() {
        val platform = ShortcutPlatform(ShortcutReach.FocusOnly)
        rule.setContent { MyceliumTheme(true) { ShortcutsSettings(platform) } }

        rule.onNodeWithText("Works only while Mycelium has focus", substring = true).assertExists()
        rule.onNodeWithContentDescription("Ask the desktop again to let the shortcut work over any app").assertDoesNotExist()
    }

    @Test
    fun whileTheDesktopIsAskedTheSettingSaysItIsWaiting() {
        val platform = ShortcutPlatform(ShortcutReach.Asking)
        rule.setContent { MyceliumTheme(true) { ShortcutsSettings(platform) } }

        rule.onNodeWithText("Waiting for the desktop to allow it.", substring = true).assertExists()
    }

    @Test
    fun aShortcutThatWorksEverywhereNeedsNoExtraSentence() {
        val platform = ShortcutPlatform(ShortcutReach.Everywhere)
        rule.setContent { MyceliumTheme(true) { ShortcutsSettings(platform) } }

        rule.onNodeWithText("Freezes the screen so you can mark up a screenshot and send it as an issue or to a chat.").assertDoesNotExist()
    }

    @Test
    fun aDismissedPromptSaysSoAndAskingAgainRebindsTheShortcut() {
        val platform = ShortcutPlatform(ShortcutReach.Refused)
        rule.setContent { MyceliumTheme(true) { ShortcutsSettings(platform) } }

        rule.onNodeWithText("dismissed or turned down", substring = true).assertExists()
        rule.onNodeWithContentDescription("Ask the desktop again to let the shortcut work over any app").performClick()

        assertEquals(listOf(KeyCombo.Default), platform.bound)
    }

    @Test
    fun aPortalThatFailedSaysSoAndAskingAgainRebindsTheShortcut() {
        val platform = ShortcutPlatform(ShortcutReach.Failed)
        rule.setContent { MyceliumTheme(true) { ShortcutsSettings(platform) } }

        rule.onNodeWithText("the desktop's shortcut service did not grant it", substring = true).assertExists()
        rule.onNodeWithText("dismissed or turned down", substring = true).assertDoesNotExist()
        rule.onNodeWithContentDescription("Ask the desktop again to let the shortcut work over any app").performClick()

        assertEquals(listOf(KeyCombo.Default), platform.bound)
    }

    @Test
    fun embeddedChromiumIsToldNotToAskTheDesktopForShortcutsOfItsOwn() {
        assertEquals(listOf("--no-sandbox", "--disable-features=GlobalShortcutsPortal"), chromiumArgs(arrayOf("--no-sandbox")).toList())
        assertEquals(listOf("--disable-features=Vulkan,GlobalShortcutsPortal"), chromiumArgs(arrayOf("--disable-features=Vulkan")).toList())
    }
}
