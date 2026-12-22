package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import mycelium.api.Indexing
import mycelium.state.Store

private const val IndexingList = "indexing"

@Composable
fun IndexingSettings(store: Store) {
    val colors = MyTheme.colors
    val state by store.state.collectAsState()
    var indexing by remember { mutableStateOf<Indexing?>(null) }
    val loadFailures by store.loadFailures.collectAsState()
    val load = { store.load(IndexingList) { indexing = store.api.indexing() } }

    LaunchedEffect(state.conversations.size) {
        load()
    }

    Column(Modifier.widthIn(max = Tokens.Size.Page), verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
        SectionTitle("Indexing")

        val rows = indexing?.nodes.orEmpty()

        if (indexing == null && IndexingList in loadFailures) {
            LoadFailedState("indexing", load)
        } else if (indexing != null && rows.isEmpty()) {
            Label("No nodes.", color = colors.textMuted)
        } else {
            Table(
                listOf(
                    Col("Node", 100.dp, weight = 2f),
                    Col("Transcripts", 88.dp, numeric = true, priority = 1),
                    Col("Imported", 72.dp, numeric = true, priority = 1),
                    Col("Conversations", 104.dp, numeric = true),
                ),
                rows.size,
                { row, column ->
                    val node = rows[row]

                    when (column) {
                        0 -> TableCell.Text(state.nodes[node.nodeId]?.name.orEmpty())
                        1 -> TableCell.Text(node.transcripts.toString(), color = colors.textMuted)
                        2 -> TableCell.Text(node.imported.toString(), color = colors.textMuted)
                        else -> TableCell.Text(node.conversations.toString(), color = colors.textMuted)
                    }
                },
            )
        }

        indexing?.let {
            Label("${it.entries} searchable messages across ${it.conversations} conversations", Modifier.padding(vertical = Tokens.Space.S2), Tokens.Type.Meta, colors.textMuted)
        }
    }
}
