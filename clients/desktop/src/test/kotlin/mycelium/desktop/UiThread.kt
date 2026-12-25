package mycelium.desktop

import kotlinx.coroutines.runBlocking
import org.jetbrains.skiko.MainUIDispatcher

internal fun <T> onUiThread(block: () -> T): T = runBlocking(MainUIDispatcher) { block() }
