package mycelium

import io.sentry.SentryEvent
import io.sentry.protocol.Message
import io.sentry.protocol.Request
import io.sentry.protocol.User
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull

class SentryJavaTest {
    @Test
    fun anEventLeavesWithoutItsTokenEmailAddressOrRequestBody() {
        val event = SentryEvent().apply {
            message = Message().apply { formatted = "sign-in failed for sam@example.com with Bearer myc_cli_0123456789abcdef" }
            request = Request().apply {
                url = "https://mycelium.example.com/auth/callback?code=the-code"
                data = "the draft message"
                headers = mapOf("Authorization" to "Bearer ghp_0123456789abcdefghijklmnopqrstuvwxyz")
            }
            user = User().apply {
                id = "7f3a"
                email = "sam@example.com"
                ipAddress = "192.0.2.7"
            }
            setExtra("note", "token ghp_0123456789abcdefghijklmnopqrstuvwxyz")
        }

        val scrubbed = scrubbed(event)
        val left = listOf(scrubbed.message?.formatted, scrubbed.request?.url, scrubbed.getExtra("note")).joinToString(" ")

        for (secret in listOf("sam@example.com", "myc_cli_0123456789abcdef", "the-code", "ghp_0123456789")) {
            assertFalse(secret in left, "$secret left in $left")
        }

        assertNull(scrubbed.request?.data)
        assertNull(scrubbed.request?.headers)
        assertEquals(Triple("7f3a", null, null), Triple(scrubbed.user?.id, scrubbed.user?.email, scrubbed.user?.ipAddress))
    }
}
