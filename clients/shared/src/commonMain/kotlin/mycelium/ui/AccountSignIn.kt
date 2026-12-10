package mycelium.ui

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import mycelium.Platform
import mycelium.state.ModelOption
import mycelium.state.Store

val LocalPlatform = compositionLocalOf<Platform?> { null }

@Composable
fun AccountSignInDialog(store: Store, session: LoginSession, onClose: () -> Unit) {
    val state by store.state.collectAsState()
    val platform = LocalPlatform.current
    val finished = state.finishedLogins[session.loginId]

    Dialog(onDismiss = onClose) {
        LoginPanel(
            session = session,
            output = state.loginOutput[session.loginId].orEmpty(),
            finished = finished,
            onOpenUrl = { url -> platform?.openUrl(url) },
            onCopy = { code -> platform?.copyToClipboard(code) },
            onInput = { text -> store.act { store.api.loginInput(session.loginId, text) } },
            framed = false,
            onClose = {
                if (finished == null) {
                    store.act { store.api.stopLogin(session.loginId) }
                }

                onClose()
            },
        )
    }
}

@Composable
fun rememberSignIn(store: Store): (PendingSignIn) -> Unit {
    var session by remember { mutableStateOf<LoginSession?>(null) }

    session?.let { AccountSignInDialog(store, it, onClose = { session = null }) }

    return { pending ->
        store.act {
            val started = store.api.startLogin(pending.node.id, pending.agent, loginMethodFor(pending.agent), pending.account)
            session = LoginSession(started.loginId, pending.agent, pending.account, pending.node.name)
        }
    }
}

@Composable
fun rememberModelSignIn(store: Store): (ModelOption) -> Unit {
    val signIn = rememberSignIn(store)

    return { option ->
        val node = option.signInNode
        val agent = option.agent

        if (node != null && agent != null) {
            signIn(PendingSignIn(node, agent, null))
        }
    }
}
