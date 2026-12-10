package mycelium.desktop

import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.onNodeWithTag
import mycelium.ui.MyceliumTheme
import mycelium.ui.Segmented
import mycelium.ui.Tokens
import org.junit.Rule
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

class RoundedContainersTest {
    @get:Rule
    val rule = createComposeRule()

    @Test
    fun onlyControlBoundariesDrawAnEdge() {
        val sources = File("../shared/src/commonMain/kotlin/mycelium/ui").walk().filter { it.extension == "kt" }.toList()
        val bordered = sources.flatMap { file -> file.readLines().mapIndexedNotNull { index, line -> if (line.contains(".border(") || line.contains("BorderStroke(")) "${file.name}:${index + 1}" else null } }

        assert(sources.isNotEmpty())
        assertEquals(emptyList(), bordered, "Draw a control's boundary with controlEdge; a rounded container stands apart by its surface")
    }

    @Test
    fun theSegmentedControlStandsOutByItsSurfaceWithoutAnOutline() {
        rule.setContent { MyceliumTheme(true) { Segmented(listOf("Day", "Week"), "Day", {}, groupLabel = "Range", modifier = Modifier.testTag("range")) } }

        val pixels = rule.onNodeWithTag("range").captureToImage().toPixelMap()
        val middle = pixels.height / 2

        assertEquals(Tokens.Dark.bgPanel, pixels[0, middle])
        assertEquals(Tokens.Dark.bgPanel, pixels[pixels.width - 1, middle])
    }
}
