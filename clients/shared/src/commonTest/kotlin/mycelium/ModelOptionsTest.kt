package mycelium

import mycelium.api.AgentInfo
import mycelium.api.HarnessModel
import mycelium.api.HarnessModels
import mycelium.api.LoginInfo
import mycelium.api.LoginState
import mycelium.api.ModelChoice
import mycelium.api.ModelProvider
import mycelium.api.NodeSummary
import mycelium.state.anyModelHint
import mycelium.state.favouriteOptions
import mycelium.state.isFavourite
import mycelium.state.ModelStatus
import mycelium.state.isLocalAddress
import mycelium.state.matching
import mycelium.state.modelOptions
import mycelium.state.withFavourite
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private fun node(id: String, name: String, vararg reports: HarnessModels) =
    NodeSummary(
        id,
        name,
        hostname = name,
        os = "linux",
        arch = "x86_64",
        version = "0.4.0",
        online = true,
        draining = false,
        agents = listOf(AgentInfo("claude", available = true), AgentInfo("codex", available = true)),
        harnessModels = reports.toList(),
    )

private val Claude = HarnessModels("claude", null, listOf(HarnessModel("opus", "Claude Opus 5.5"), HarnessModel("sonnet", "Claude Sonnet 5.5")), "opus", "2026-10-27T10:00:00Z")

private val Codex = HarnessModels("codex", null, listOf(HarnessModel("sol", "GPT-6.1 Sol")), "sol", "2026-10-27T10:00:00Z")

private val Laptop = node("n1", "laptop", Claude)

private val Orion = node("n2", "orion", Claude, Codex)

class ModelOptionsTest {
    @Test
    fun aModelTheChosenNodeLacksIsOfferedButGreyedWithWhereItLives() {
        val options = modelOptions(listOf(Laptop, Orion), Laptop, emptyList())
        val sol = options.first { it.name == "GPT-6.1 Sol" }

        assertFalse(sol.available)
        assertEquals("On orion", sol.where)
        assertTrue(options.first { it.name == "Claude Opus 5.5" }.available)
    }

    @Test
    fun aModelBothNodesHaveIsListedOnceAndAvailable() {
        val options = modelOptions(listOf(Laptop, Orion), Laptop, emptyList()).filter { it.agent == "claude" }

        assertEquals(listOf("Claude Opus 5.5", "Claude Sonnet 5.5"), options.map { it.name })
    }

    @Test
    fun withoutAChosenNodeEveryModelIsAvailable() {
        assertTrue(modelOptions(listOf(Laptop, Orion), null, emptyList()).all { it.available })
    }

    @Test
    fun favouritesKeepTheirSavedOrderNotTheOrderOfTheMenu() {
        val options = modelOptions(listOf(Laptop, Orion), Laptop, emptyList())
        val saved = listOf(ModelChoice(agent = "codex", model = "sol"), ModelChoice(agent = "claude", model = "opus"))
        val favourites = saved.favouriteOptions(options, emptyList())

        assertEquals(listOf("GPT-6.1 Sol", "Claude Opus 5.5"), favourites.map { it.name })
        assertEquals("GPT-6.1 Sol, then Claude Opus 5.5", anyModelHint(favourites))
    }

    @Test
    fun aFavouriteThatNamesOnlyTheHarnessStaysFirstWhileThatHarnessCanRun() {
        val options = modelOptions(listOf(Orion), Orion, emptyList())
        val saved = listOf(ModelChoice(agent = "claude"), ModelChoice(agent = "codex", model = "sol"))

        val usable = saved.favouriteOptions(options, emptyList()).filter { it.available }

        assertEquals(listOf("claude", "codex"), usable.map { it.agent })
        assertEquals(null, usable.first().choice().model)
    }

    @Test
    fun aFavouriteThatNamesOnlyAHarnessNoNodeHereCanRunIsNotUsable() {
        val options = modelOptions(listOf(Laptop, Orion), Laptop, emptyList())

        val favourites = listOf(ModelChoice(agent = "codex")).favouriteOptions(options, emptyList())

        assertFalse(favourites.single().available)
    }

    @Test
    fun aStarAddsAModelToTheEndAndAnotherPressRemovesIt() {
        val options = modelOptions(listOf(Laptop), Laptop, emptyList())
        val opus = options.first { it.model == "opus" }
        val sonnet = options.first { it.model == "sonnet" }
        val starred = emptyList<ModelChoice>().withFavourite(opus, true).withFavourite(sonnet, true)

        assertEquals(listOf("opus", "sonnet"), starred.map { it.model })
        assertTrue(starred.isFavourite(opus))
        assertEquals(listOf("sonnet"), starred.withFavourite(opus, false).map { it.model })
    }

    @Test
    fun aFavouriteSavedWithAnAccountIsStillTheSameModelWhenUnstarred() {
        val opus = modelOptions(listOf(Laptop), Laptop, emptyList()).first { it.model == "opus" }
        val saved = listOf(ModelChoice(agent = "claude", model = "opus", account = "sam@example.com"))

        assertTrue(saved.isFavourite(opus))
        assertEquals(emptyList(), saved.withFavourite(opus, false))
    }

    @Test
    fun searchMatchesTheModelNameOrTheHarness() {
        val options = modelOptions(listOf(Laptop, Orion), Laptop, emptyList())

        assertEquals(listOf("GPT-6.1 Sol"), options.matching("sol").map { it.name })
        assertEquals(listOf("Claude Opus 5.5", "Claude Sonnet 5.5"), options.matching("claude code").map { it.name })
        assertEquals(emptyList(), options.matching("nothing like this"))
    }

    @Test
    fun chatModelsAreSectionedByProviderAndVendorAndSearchableByProviderName() {
        val providers = listOf(
            ModelProvider("p1", "ollama", "Ollama", models = listOf("qwen3"), createdAt = "2026-01-01T00:00:00Z"),
            ModelProvider("p2", "openrouter", "OpenRouter", models = listOf("anthropic/claude-sonnet-5-5", "anthropic/claude-haiku-5-5"), createdAt = "2026-01-01T00:00:00Z"),
        )
        val options = modelOptions(emptyList(), null, providers)

        assertEquals(listOf("Ollama", "OpenRouter · anthropic", "OpenRouter · anthropic"), options.map { it.section })
        assertEquals(listOf("anthropic/claude-sonnet-5-5"), options.matching("router sonnet").map { it.name })
    }

    @Test
    fun aModelWithNoSignedInAccountOnItsNodeNeedsSignInThere() {
        val opus = modelOptions(listOf(Laptop), Laptop, emptyList()).first { it.model == "opus" }

        assertEquals(ModelStatus.SignIn, opus.status)
        assertEquals("laptop", opus.signInNode?.name)
    }

    @Test
    fun aModelOnAnOfflineNodeSaysTheNodeIsOffline() {
        val offline = Laptop.copy(online = false, logins = listOf(LoginInfo("claude", "sam@example.com", "oauth_token", LoginState.SignedIn)))

        assertEquals(ModelStatus.NodeOffline, modelOptions(listOf(offline), offline, emptyList()).first { it.model == "opus" }.status)
    }

    @Test
    fun aModelWhoseEverySignedInAccountIsSpentIsAtItsLimitAndOneWithRoomIsReady() {
        val spent = LoginInfo("claude", "sam@example.com", "oauth_token", LoginState.SignedIn, outOfCredits = true)
        val room = LoginInfo("claude", "work@example.org", "oauth_token", LoginState.SignedIn, usageLeft = 40)

        val spentLaptop = Laptop.copy(logins = listOf(spent))

        assertEquals(ModelStatus.AtLimit, modelOptions(listOf(spentLaptop), spentLaptop, emptyList()).first { it.model == "opus" }.status)
        assertEquals(ModelStatus.Ready, modelOptions(listOf(Laptop.copy(logins = listOf(spent, room))), null, emptyList()).first { it.model == "opus" }.status)
    }

    @Test
    fun withNoNodeChosenSignInIsOfferedOnAnOnlineNodeThatHasTheModel() {
        val offline = Orion.copy(online = false)

        val sol = modelOptions(listOf(Laptop, offline), null, emptyList()).first { it.model == "sol" }

        assertEquals(ModelStatus.NodeOffline, sol.status)
        assertEquals("laptop", modelOptions(listOf(Laptop, offline), null, emptyList()).first { it.model == "opus" }.signInNode?.name)
    }

    @Test
    fun aRemoteProviderWithoutAKeyOffersItsModelsAsNeedingAKey() {
        val keyless = ModelProvider("p1", "openai_compatible", "SubQ", baseUrl = "https://subq.example.com/v1", models = listOf("savant"), createdAt = "2026-01-01T00:00:00Z")
        val keyed = keyless.copy(id = "p2", keyHint = "wxyz")

        val statuses = modelOptions(emptyList(), null, listOf(keyless, keyed)).associate { it.providerId to it.status }

        assertEquals(mapOf<String?, ModelStatus>("p1" to ModelStatus.NeedsKey, "p2" to ModelStatus.Ready), statuses)
    }

    @Test
    fun providersOnThisNetworkWorkWithoutAKey() {
        val local = listOf("http://localhost:11434/v1", "http://box:11434/v1", "http://192.168.1.20:8080/v1", "http://172.20.0.4/v1", "http://100.101.2.3:11434", "http://[::1]:11434/v1", "http://workstation.tail1234.ts.net:11434/v1", "http://nas.local/v1")
        val remote = listOf("https://subq.example.com/v1", "https://openrouter.ai/api/v1", "http://172.40.0.4/v1", "http://8.8.8.8/v1", null)

        assertEquals(local, local.filter(::isLocalAddress))
        assertEquals(emptyList<String?>(), remote.filter(::isLocalAddress))
    }
}
