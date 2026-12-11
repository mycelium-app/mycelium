package mycelium

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ErrorScrubberTest {
    @Test
    fun aReportLeavesWithoutItsTokensEmailAddressesOrRequestBody() {
        val event = """{"message":"sign-in failed for sam@example.com with Bearer myc_cli_0123456789abcdef","request":{"url":"https://mycelium.example.com/auth/callback?code=the-code&state=s1&page=2","data":"the draft message","headers":{"Authorization":"x"}},"user":{"id":"7f3a","email":"sam@example.com","ip_address":"192.0.2.7"},"extra":{"token":"ghp_0123456789abcdefghijklmnopqrstuvwxyz"}}"""

        val scrubbed = ErrorScrubber.eventJson(event)

        for (secret in listOf("sam@example.com", "myc_cli_0123456789abcdef", "the-code", "the draft message", "192.0.2.7", "ghp_0123456789")) {
            assertFalse(secret in scrubbed, "$secret left in $scrubbed")
        }

        assertTrue("sign-in failed for" in scrubbed, scrubbed)
        assertTrue("page=2" in scrubbed, scrubbed)
        assertTrue("\"id\":\"7f3a\"" in scrubbed, scrubbed)
    }

    @Test
    fun ordinaryTextIsLeftAsItIs() {
        assertEquals("Size(1011 x 2147483647) is out of range at line 3.", ErrorScrubber.text("Size(1011 x 2147483647) is out of range at line 3."))
    }
}
