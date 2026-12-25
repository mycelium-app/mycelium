package mycelium.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import mycelium.api.Project

@Composable
internal fun TabSidebar(modifier: Modifier, content: @Composable ColumnScope.() -> Unit) {
    Column(modifier.verticalScrollWithBar().padding(horizontal = Tokens.Space.S1_5, vertical = Tokens.Space.S2), content = content)
}

@Composable
internal fun SidebarHeading(text: String, action: (@Composable () -> Unit)? = null) {
    Row(
        Modifier.fillMaxWidth().padding(top = Tokens.Space.S3).heightIn(min = rowHeight()).padding(start = Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Label(text, Modifier.weight(1f).semantics { heading() }, Tokens.Type.Meta, MyTheme.colors.textMuted, maxLines = 1)
        action?.invoke()
    }
}

@Composable
internal fun SidebarItem(text: String, selected: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, count: Int = 0, busy: Boolean = false, detail: String? = null, description: String = listOfNotNull(text, count.takeIf { it > 0 }, detail).joinToString(", "), leading: (@Composable () -> Unit)? = null) {
    val colors = MyTheme.colors
    val state = if (busy) "Saving" else if (selected) "Selected" else "Not selected"

    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = rowHeight())
            .pressable(onClick, description = description, shape = BlockShape, selected = selected, stateDescription = state)
            .padding(horizontal = Tokens.Space.S2),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leading != null) {
            Box(Modifier.size(Tokens.Size.IconMd), contentAlignment = Alignment.Center) { leading() }
        }

        Label(text, Modifier.weight(1f), color = if (busy) colors.textMuted else colors.text, maxLines = 1)

        if (count > 0) {
            Label(count.toString(), style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1)
        }

        detail?.let { Label(it, style = Tokens.Type.Meta, color = colors.textMuted, maxLines = 1) }
    }
}

@Composable
internal fun SidebarItem(text: String, icon: MyIcon, selected: Boolean, onClick: () -> Unit, modifier: Modifier = Modifier, count: Int = 0, busy: Boolean = false) {
    SidebarItem(text, selected, onClick, modifier, count, busy) { Icon(icon, MyTheme.colors.textMuted, Tokens.Size.IconMd) }
}

@Composable
internal fun SidebarProject(name: String, projects: Collection<Project>, selected: Boolean, onClick: () -> Unit, count: Int = 0) {
    SidebarItem(name.ifEmpty { "No project" }, selected, onClick, count = count) {
        val project = projects.firstOrNull { it.name.equals(name, ignoreCase = true) }

        if (project != null) {
            ProjectIcon(project)
        } else {
            Dot(MyTheme.colors.textFaint)
        }
    }
}
