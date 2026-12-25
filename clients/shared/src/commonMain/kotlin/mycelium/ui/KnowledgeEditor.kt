package mycelium.ui

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics

@Composable
fun KnowledgeEditor(text: String, onTextChange: (String) -> Unit, label: String, onOpenLink: (String) -> Unit, modifier: Modifier = Modifier) {
    val colors = MyTheme.colors

    BasicTextField(text, onTextChange, modifier.fillMaxWidth().semantics { contentDescription = label }, textStyle = Tokens.Type.Prose.themed().copy(color = colors.text), cursorBrush = SolidColor(colors.text))
}
