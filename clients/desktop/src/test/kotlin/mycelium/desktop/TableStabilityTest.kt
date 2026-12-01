package mycelium.desktop

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.dp
import mycelium.ui.Col
import mycelium.ui.MyceliumTheme
import mycelium.ui.Table
import mycelium.ui.TableCell
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertEquals

class TableStabilityTest {
    @get:Rule
    val rule = createComposeRule()

    @Test
    fun aPagedTableKeepsItsColumnsWhereTheyAreWhenTheNextPageHasLongerText() {
        var names by mutableStateOf(listOf("atlas", "orion"))

        rule.setContent {
            MyceliumTheme {
                Table(
                    listOf(Col("Name", 40.dp), Col("Kind", 40.dp)),
                    names.size,
                    { row, column -> TableCell.Text(if (column == 0) names[row] else "chat") },
                    fill = false,
                    onNearEnd = {},
                )
            }
        }

        val kind = rule.onNodeWithText("Kind").getUnclippedBoundsInRoot()
        names = names + "a conversation from the next page with a much longer title"
        rule.waitForIdle()

        assertEquals(kind, rule.onNodeWithText("Kind").getUnclippedBoundsInRoot())
    }
}
