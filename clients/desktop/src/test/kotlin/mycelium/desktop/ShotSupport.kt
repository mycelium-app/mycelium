package mycelium.desktop

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.graphics.asSkiaBitmap
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.text.TextLayoutResult
import java.io.File
import kotlin.test.assertFalse

private val ShotsFolder = File("/tmp/mycelium-build-flag-adopt/shots")

@OptIn(ExperimentalTestApi::class)
internal fun ComposeUiTest.saveShot(name: String) {
    waitForIdle()
    val bitmap = onAllNodes(isRoot()).onLast().captureToImage().asSkiaBitmap()
    val bytes = org.jetbrains.skia.Image.makeFromBitmap(bitmap).encodeToData(org.jetbrains.skia.EncodedImageFormat.PNG)!!.bytes

    ShotsFolder.mkdirs()
    File(ShotsFolder, "$name.png").writeBytes(bytes)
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
