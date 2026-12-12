package mycelium.desktop

import kotlin.test.Test
import kotlin.test.assertEquals
import mycelium.state.ShortcutReach

class PortalAnswerTest {
    private val session = PortalAnswer.Answered(0, mapOf("session_handle" to "/org/freedesktop/portal/desktop/session/1_2/mycelium_a"))

    @Test
    fun aPromptTheUserCancelledIsRefused() {
        assertEquals(ShortcutReach.Refused, shortcutReachOf(PortalAnswer.Answered(1, emptyMap()), null))
        assertEquals(ShortcutReach.Refused, shortcutReachOf(session, PortalAnswer.Answered(1, emptyMap())))
    }

    @Test
    fun aPortalThatEndsTheRequestWithAnErrorHasFailedRatherThanBeenTurnedDown() {
        assertEquals(ShortcutReach.Failed, shortcutReachOf(PortalAnswer.Answered(2, emptyMap()), null))
        assertEquals(ShortcutReach.Failed, shortcutReachOf(session, PortalAnswer.Answered(2, emptyMap())))
    }

    @Test
    fun aPortalThatNeverAnswersHasFailed() {
        assertEquals(ShortcutReach.Failed, shortcutReachOf(PortalAnswer.Silent, null))
        assertEquals(ShortcutReach.Failed, shortcutReachOf(session, PortalAnswer.Silent))
    }

    @Test
    fun aDesktopWithoutTheGlobalShortcutsPortalOnlyOffersTheShortcutWhileFocused() {
        assertEquals(ShortcutReach.FocusOnly, shortcutReachOf(PortalAnswer.Errored("org.freedesktop.DBus.Error.UnknownMethod"), null))
        assertEquals(ShortcutReach.FocusOnly, shortcutReachOf(PortalAnswer.Errored("org.freedesktop.DBus.Error.ServiceUnknown"), null))
    }

    @Test
    fun aPortalCallThatIsRejectedHasFailed() {
        assertEquals(ShortcutReach.Failed, shortcutReachOf(PortalAnswer.Errored("org.freedesktop.portal.Error.InvalidArgument"), null))
    }

    @Test
    fun aGrantedSessionWithoutAHandleHasFailed() {
        assertEquals(ShortcutReach.Failed, shortcutReachOf(PortalAnswer.Answered(0, emptyMap()), null))
    }

    @Test
    fun aBoundShortcutWorksEverywhere() {
        assertEquals(ShortcutReach.Everywhere, shortcutReachOf(session, PortalAnswer.Answered(0, mapOf("shortcuts" to listOf("report-from-anywhere")))))
    }

    @Test
    fun aBindingWhoseAnswerListsNoShortcutsStillWorksEverywhere() {
        assertEquals(ShortcutReach.Everywhere, shortcutReachOf(session, PortalAnswer.Answered(0, emptyMap())))
    }

    @Test
    fun aBindingThatGrantsNoShortcutIsRefused() {
        assertEquals(ShortcutReach.Refused, shortcutReachOf(session, PortalAnswer.Answered(0, mapOf("shortcuts" to emptyList<Any>()))))
    }
}
