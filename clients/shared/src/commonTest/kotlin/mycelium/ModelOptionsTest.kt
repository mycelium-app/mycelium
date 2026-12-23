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
import mycelium.state.needsKey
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
    fun aModelTakesItsNameFromTheNewestReportSoAnOldListNeverRenamesItOrDuplicatesAName() {
        val fresh = HarnessModels("claude", null, listOf(HarnessModel("opus", "Opus 5.6"), HarnessModel("claude-opus-5-5", "Opus 5.5")), "opus", "2026-12-23T19:00:00Z")
        val stale = HarnessModels("claude", null, listOf(HarnessModel("opus", "Opus 5.5")), "opus", "2026-12-01T09:00:00Z")
        val names = modelOptions(listOf(node("n1", "willow", fresh), node("n2", "atlas", stale)), null, emptyList()).filter { it.agent == "claude" }.map { it.name }

        assertEquals(listOf("Opus 5.6", "Opus 5.5"), names)
    }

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
    fun aProviderNeedsAKeyOnlyWhenItHasNoKeyAndListsNoModels() {
        val keylessWithModels = ModelProvider("p1", "openai_compatible", "Ollama", baseUrl = "http://box:11434/v1", models = listOf("qwen3"), createdAt = "2026-01-01T00:00:00Z")
        val keylessWithoutModels = keylessWithModels.copy(id = "p2", name = "SubQ", models = emptyList())
        val keyedWithoutModels = keylessWithoutModels.copy(id = "p3", keyHint = "••••wxyz")

        assertEquals(listOf("p2"), listOf(keylessWithModels, keylessWithoutModels, keyedWithoutModels).filter { it.needsKey() }.map { it.id })
    }

    @Test
    fun openCodeIsOfferedBeforeItIsInstalledOnceItHasAProvider() {
        val agents = Laptop.agents + AgentInfo("opencode", available = false)
        val models = HarnessModels("opencode", "SubQ", listOf(HarnessModel("subq/subq-savant-1.4", "SubQ Savant 1.4")), null, "2026-12-16T10:00:00Z")
        val unset = Laptop.copy(agents = agents)
        val ready = unset.copy(logins = listOf(LoginInfo("opencode", "SubQ", "provider", LoginState.SignedIn)), harnessModels = Laptop.harnessModels + models)

        val savant = modelOptions(listOf(ready), ready, emptyList()).single { it.agent == "opencode" }

        assertEquals(listOf("OpenCode", "SubQ Savant 1.4"), listOf(savant.harness, savant.name))
        assertEquals(ModelStatus.Ready, savant.status)
        assertTrue(modelOptions(listOf(unset), unset, emptyList()).none { it.agent == "opencode" })
    }
}
