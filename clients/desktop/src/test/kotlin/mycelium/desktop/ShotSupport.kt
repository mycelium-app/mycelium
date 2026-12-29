package mycelium.desktop

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onLast
import androidx.compose.ui.text.TextLayoutResult
import java.io.File
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private val ShotsFolder = File("/tmp/mycelium-build-flag-adopt/shots")

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.saveShot(name: String, folder: File = ShotsFolder) {
    waitForIdle()
    val bitmap = onAllNodes(isRoot()).onLast().captureToImage().asSkiaBitmap()
    val bytes = org.jetbrains.skia.Image.makeFromBitmap(bitmap).encodeToData(org.jetbrains.skia.EncodedImageFormat.PNG)!!.bytes

    folder.mkdirs()
    File(folder, "$name.png").writeBytes(bytes)
}

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.textIsWhole(texts: List<String>) {
    for (text in texts) {
        for (node in onAllNodesWithText(text, substring = true, useUnmergedTree = true).fetchSemanticsNodes()) {
            val layouts = mutableListOf<TextLayoutResult>()
            node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)

            val layout = layouts.single()
            val wider = !layout.layoutInput.softWrap && layout.multiParagraph.intrinsics.maxIntrinsicWidth > layout.size.width + 1

            assertFalse(wider || layout.didOverflowHeight || (0 until layout.lineCount).any(layout::isLineEllipsized), "\"${layout.layoutInput.text}\" is cut off")
        }
    }
}

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.textClearOfTheEdges(width: Int, inset: Float = 12f) {
    for (node in onAllNodesWithText("", substring = true, useUnmergedTree = true).fetchSemanticsNodes()) {
        val bounds = node.boundsInWindow.takeIf { it.width > 0f } ?: continue

        assertTrue(bounds.left >= inset && bounds.right <= width - inset, "$bounds of ${node.config} is within $inset px of the edge of the $width px window")
    }
}

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.startsAt(text: String, left: Float) {
    val bounds = onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().first().boundsInWindow

    assertTrue(kotlin.math.abs(bounds.left - left) <= 1f, "\"$text\" starts at ${bounds.left}, not $left")
}

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.checkboxStartsWith(description: String, text: String, box: Float = 16f) {
    val target = onNodeWithContentDescription(description, useUnmergedTree = true).fetchSemanticsNode().boundsInWindow
    val visible = target.left + (target.width - box) / 2
    val heading = onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().first().boundsInWindow.left

    assertTrue(kotlin.math.abs(visible - heading) <= 1f, "the \"$description\" box starts at $visible, not at \"$text\" ($heading)")
}
