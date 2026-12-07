package mycelium

import kotlin.test.Test
import kotlin.test.assertEquals
import mycelium.api.Attachment
import mycelium.state.MarkedText
import mycelium.state.MessageSegment
import mycelium.state.imageMarkdown
import mycelium.state.messageSegments
import mycelium.state.serialisedPastes
import mycelium.state.withImageMarkers

class InlineImageOrderTest {
    private val first = "a".repeat(64)
    private val second = "b".repeat(64)

    private fun composed(): Pair<String, Map<Char, Int>> {
        val withFirst = withImageMarkers(MarkedText("The sheet has no edge:", 22, emptyMap()), listOf(1), emptySet())
        val typed = MarkedText(withFirst.text + "and on the phone the chips clip:", withFirst.text.length + 32, withFirst.images)
        val withSecond = withImageMarkers(typed, listOf(2), emptySet())

        return withSecond.text to withSecond.images
    }

    @Test
    fun aSentMessageKeepsEachImageWhereItWasPasted() {
        val (text, images) = composed()
        val tokens = images.mapValues { (_, id) -> if (id == 1) imageMarkdown("sheet.png", first) else imageMarkdown("phone.png", second) }

        val sent = serialisedPastes(text, emptyMap(), images = tokens).trim()

        assertEquals("The sheet has no edge:\n![sheet.png](/api/v1/attachments/$first)\nand on the phone the chips clip:\n![phone.png](/api/v1/attachments/$second)", sent)
    }

    @Test
    fun aQueuedOrSentMessageShowsTextAndImagesInTheirOrder() {
        val text = "The sheet has no edge:\n![sheet.png](/api/v1/attachments/$first)\nand on the phone the chips clip:\n![phone.png](/api/v1/attachments/$second)"
        val attachments = listOf(Attachment(second, "phone.png", "image/png", 10), Attachment(first, "sheet.png", "image/png", 10))

        val order = messageSegments(text, attachments).map {
            when (it) {
                is MessageSegment.Text -> it.text
                is MessageSegment.Image -> it.image.name
            }
        }

        assertEquals(listOf("The sheet has no edge:", "sheet.png", "and on the phone the chips clip:", "phone.png"), order)
    }

    @Test
    fun anImageTheTextDoesNotPlaceGoesAfterIt() {
        val attachments = listOf(Attachment(first, "old.png", "image/png", 10))

        val order = messageSegments("No inline images here", attachments).map { (it as? MessageSegment.Image)?.image?.name ?: (it as MessageSegment.Text).text }

        assertEquals(listOf("No inline images here", "old.png"), order)
    }
}
