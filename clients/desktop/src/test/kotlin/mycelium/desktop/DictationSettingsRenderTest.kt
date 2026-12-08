package mycelium.desktop

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.InternalComposeUiApi
import androidx.compose.ui.Modifier
import kotlinx.coroutines.runBlocking
import mycelium.AudioRecorder
import mycelium.Dictation
import mycelium.DictationProblem
import mycelium.Platform
import mycelium.api.Me
import mycelium.state.Store
import mycelium.ui.LocalPlatform
import mycelium.ui.MyTheme
import mycelium.ui.SettingsScreen
import mycelium.ui.SettingsSection
import org.junit.Rule
import kotlin.test.Test
import kotlin.test.assertTrue

private const val OpenRouterSpeech = """{"provider_id":"p1","name":"OpenRouter","model":"mistralai/voxtral-mini-transcribe-3-0"}"""

private const val Providers = """[{"id":"p1","kind":"openai_compatible","name":"OpenRouter","base_url":"https://openrouter.ai/api/v1","models":["mistralai/voxtral-mini-transcribe-3-0"],"speech_to_text_models":["mistralai/voxtral-mini-transcribe-3-0"],"created_at":"2026-10-22T10:00:00Z"}]"""

private fun privacy(speech: String, local: String) = """{"speech_to_text_provider":$speech,"speech_to_text_local":$local}"""

private fun local(state: String, downloaded: Long, total: Long, failure: String = "null") = """{"model_id":"example/speech-small","state":"$state","downloaded_bytes":$downloaded,"total_bytes":$total,"failure":$failure}"""

private object BothRecognisers : Platform by QuietPlatform {
    override fun dictation(): Dictation = object : Dictation {
        override fun start(onHeard: (String) -> Unit, onStopped: (DictationProblem?) -> Unit, onHearing: (String) -> Unit) = Unit

        override fun stop() = Unit
    }

    override fun audioRecorder(): AudioRecorder = object : AudioRecorder {
        override fun start(onStopped: (DictationProblem?) -> Unit) = Unit

        override suspend fun stop(): ByteArray = ByteArray(0)
    }
}

@OptIn(InternalComposeUiApi::class)
class DictationSettingsRenderTest {
    @get:Rule
    val scopes = TestScopes()

    private fun render(name: String, privacy: String, phone: Boolean = false, platform: Platform? = null) {
        val api = fakeApi(extra = mapOf("/experiments" to EnabledExperiments, "/privacy" to privacy, "/model-providers" to Providers))
        val store = Store(api, scopes.create(), platform).also {
            runBlocking {
                it.refresh()
                it.speech.load()
            }
        }
        val rendered = renderAt(name, true, phone, height = if (phone) 1400 else 1240) {
            CompositionLocalProvider(LocalPlatform provides platform) {
                Box(Modifier.fillMaxSize().background(MyTheme.colors.bgContent)) {
                    SettingsScreen(store, Me("u", "sam@example.com", "Sam"), "https://mycelium.test", startOn = SettingsSection.Dictation, onSignOut = {})
                }
            }
        }

        assertTrue(rendered.length() > 5_000)
    }

    @Test
    fun dictationSettingsRenderEveryStateOfTheLocalModel() {
        render("dictation-provider", privacy(OpenRouterSpeech, "null"))
        render("dictation-downloading", privacy("null", local("downloading", 46_000_000, 113_000_000)))
        render("dictation-ready", privacy("null", local("ready", 113_000_000, 113_000_000)))
        render("dictation-failed", privacy("null", local("failed", 0, 0, "\"Hugging Face has no model called example/speech-smal. Check the id and try again.\"")))
        render("dictation-nothing", privacy("null", "null"))
        render("dictation-provider", privacy(OpenRouterSpeech, "null"), phone = true)
        render("dictation-downloading", privacy("null", local("downloading", 46_000_000, 113_000_000)), phone = true)
        render("dictation-both-recognisers", privacy(OpenRouterSpeech, "null"), platform = BothRecognisers)
    }
}
