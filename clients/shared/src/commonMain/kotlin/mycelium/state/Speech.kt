package mycelium.state

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import mycelium.Platform
import mycelium.api.ChooseLocalSpeechModelRequest
import mycelium.api.ChooseSpeechModelRequest
import mycelium.api.MyceliumApi
import mycelium.api.PrivacySettings

const val SpeechToTextProvider = "provider"
const val SpeechToTextDevice = "device"

private const val SpeechToTextKey = "voice-speech-to-text"
const val LevelPollMillis = 100L
const val PauseMillis = 1_500L
const val HeardLevel = 0.08f

data class SpeechState(
    val privacy: PrivacySettings = PrivacySettings(),
    val loaded: Boolean = false,
    val speechToText: String? = null,
)

fun PrivacySettings.hasSpeechToText(): Boolean = speechToTextProvider != null || speechToTextLocal != null

class SpeechStore(private val api: MyceliumApi, private val platform: Platform?) {
    private val mutableState = MutableStateFlow(SpeechState(speechToText = platform?.loadPreference(SpeechToTextKey)))

    val state: StateFlow<SpeechState> = mutableState.asStateFlow()

    fun speechToTextChoice(): String {
        val chosen = mutableState.value.speechToText
        val deviceAvailable = platform?.dictation() != null
        val providerAvailable = platform?.audioRecorder() != null

        return when {
            !deviceAvailable -> SpeechToTextProvider
            !providerAvailable -> SpeechToTextDevice
            chosen != null -> chosen
            !mutableState.value.privacy.hasSpeechToText() -> SpeechToTextDevice
            else -> SpeechToTextProvider
        }
    }

    suspend fun load() {
        val privacy = try {
            api.privacy()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            return
        }

        mutableState.update { it.copy(privacy = privacy, loaded = true) }
    }

    suspend fun chooseLocalModel(modelId: String) {
        val saved = api.chooseLocalSpeechModel(ChooseLocalSpeechModelRequest(modelId))

        mutableState.update { it.copy(privacy = saved, loaded = true) }
    }

    suspend fun removeLocalModel() {
        val saved = api.removeLocalSpeechModel()

        mutableState.update { it.copy(privacy = saved, loaded = true) }
    }

    suspend fun chooseSpeechModel(purpose: String, providerId: String, model: String) {
        val saved = api.chooseSpeechModel(purpose, ChooseSpeechModelRequest(providerId, model))

        mutableState.update { it.copy(privacy = saved, loaded = true) }
    }

    fun setSpeechToText(choice: String) {
        platform?.savePreference(SpeechToTextKey, choice)
        mutableState.update { it.copy(speechToText = choice) }
    }
}
