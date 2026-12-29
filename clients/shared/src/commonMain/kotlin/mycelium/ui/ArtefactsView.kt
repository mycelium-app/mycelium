package mycelium.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import mycelium.Platform

val LocalOpenInArtefacts = staticCompositionLocalOf<((String) -> Unit)?> { null }

@Composable
fun artefactsOpener(): (String) -> Unit {
    val opener = LocalOpenInArtefacts.current
    val platform = LocalPlatform.current

    return opener ?: { url -> platform?.openUrl(url) }
}

@Composable
internal fun ArtefactsView(platform: Platform, url: String, modifier: Modifier = Modifier) {
    if (platform.embedsOtherSites) {
        platform.WebContent(url, null, modifier)
    } else {
        Box(modifier, contentAlignment = Alignment.Center) {
            MyButton({ platform.openUrl(url) }, text = "Open Artefacts", icon = MyIcon.External, variant = ButtonVariant.Outline)
        }
    }
}

@Composable
internal fun ArtefactsPage(platform: Platform, url: String) {
    Column(Modifier.fillMaxSize()) {
        Bar {
            OpenListButton("Artefacts sections")
            BarTitle("Artefacts", Modifier.weight(1f))
            MyButton({ platform.openUrl(url) }, icon = MyIcon.Globe, description = "Open in browser", muted = true)
        }

        ArtefactsView(platform, url, Modifier.weight(1f).fillMaxWidth())
    }
}
