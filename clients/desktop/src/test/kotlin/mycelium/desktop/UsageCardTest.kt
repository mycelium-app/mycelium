package mycelium.desktop

import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.runDesktopComposeUiTest
import androidx.compose.ui.test.ComposeUiTest
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.performTouchInput
import mycelium.ui.LocalTouch
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.graphics.asSkiaBitmap
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.seconds
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.test.junit4.ComposeContentTestRule
import mycelium.ui.Meter
import mycelium.ui.MyTheme
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import io.ktor.client.engine.mock.MockEngine
import io.ktor.client.engine.mock.respond
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.http.headersOf
import kotlinx.coroutines.runBlocking
import mycelium.Connection
import mycelium.DeviceInfo
import mycelium.Platform
import mycelium.api.Me
import mycelium.api.UsageWindow
import mycelium.state.AgentAccount
import mycelium.api.ApiCost
import mycelium.api.ModelProviderUsage
import mycelium.api.OpenRouterSpend
import mycelium.ui.UsageCard
import mycelium.ui.UseResetDialog
import mycelium.ui.UseResets
import mycelium.api.MyceliumApi
import mycelium.api.ResetCredit
import mycelium.api.ResetCredits
import mycelium.state.Store
import mycelium.ui.MyceliumTheme
import mycelium.ui.Route
import mycelium.ui.Shell
import org.junit.Rule
import kotlin.test.Test
import kotlin.time.Duration.Companion.days
import kotlin.time.Duration.Companion.minutes
import kotlin.test.assertTrue
import kotlin.test.assertEquals
import java.util.concurrent.atomic.AtomicInteger

private object UsageCardPlatform : Platform {
    override val originUrl: String? = null
    override val signsInThroughTheBrowser = false
    override fun loadConnection(): Connection? = null
    override fun saveConnection(connection: Connection?) = Unit
    override fun device() = DeviceInfo("Desktop", "host", "linux", "x86_64")
    override fun approveCode(): String? = null
    override fun currentPath() = "/"
    override fun navigate(url: String) = Unit
    override fun openUrl(url: String) = Unit
    override fun copyToClipboard(text: String) = Unit
}

private const val UsageCardNodes = """[{"id":"n1","name":"laptop","hostname":"laptop","os":"linux","arch":"x86_64","version":"v0.1.13","online":true,"draining":false,
"agents":[{"agent":"claude","version":"2.1.308","available":true}],
"logins":[
 {"agent":"claude","account":"ann@example.net","method":"oauth_token","state":"signed_in","usage_read_at":"2099-01-01T10:00:00Z",
  "windows":[{"name":"seven_day","used_percent":10.0,"resets_at":"2099-01-05T10:00:00Z"}]},
 {"agent":"claude","account":"quiet@example.org","method":"oauth_token","state":"signed_in"},
 {"agent":"claude","account":"work@example.com","method":"oauth_token","state":"signed_in","usage_read_at":"2099-01-01T10:00:00Z",
  "windows":[{"name":"five_hour","used_percent":40.0,"resets_at":"2099-01-01T22:30:00Z"}]}],
"sessions":[]}]"""

private const val UsageCardConversations = """[{"id":"c1","owner":"u","node_id":"n1","agent":"claude","cwd":"/work/app","title":"Open chat","status":"done","account":"work@example.com",
"acp_session_id":"s","mode":null,"model":null,"created_at":"2026-10-22T10:00:00Z","updated_at":"2026-10-22T10:00:00Z","archived_at":null}]"""

private const val UsageCardAssistants = """[{"id":"as1","name":"Archivist","group_id":null,"preferences":{"models":[],"nodes":[],"chat_first":true},"conversation_id":"c1","state":"idle","created_at":"2026-10-22T10:00:00Z"}]"""

@OptIn(ExperimentalTestApi::class)
class UsageCardTest {
    @get:Rule
    val rule = createComposeRule()

    @get:Rule
    val scopes = TestScopes()

    private fun showShell(openRouter: Boolean = false, failAfterFirst: Boolean = false, nodes: String = UsageCardNodes, initialRoute: Route = Route.Chat("c1"), phone: Boolean = false, setContent: (@Composable () -> Unit) -> Unit = { rule.setContent(it) }, prepare: (Store) -> Unit = {}): AtomicInteger {
        val usageRequests = AtomicInteger()
        val json = headersOf(HttpHeaders.ContentType, "application/json")
        val engine = MockEngine { request ->
            val path = request.url.encodedPath
            if (path.endsWith("/model-provider-usage") && usageRequests.incrementAndGet() > 1 && failAfterFirst) {
                return@MockEngine respond("{}", HttpStatusCode.BadGateway, json)
            }

            val body = when {
                path.endsWith("/model-provider-usage") -> if (openRouter) """[{"provider_id":"p1","name":"Work key","read_at":"2099-01-01T10:00:00Z","spend":{"total":12.345,"daily":0.125,"weekly":2.0,"monthly":8.5,"limit_remaining":87.655}}]""" else "[]"
                path.endsWith("/nodes") -> if (openRouter) "[]" else nodes
                path.endsWith("/conversations") -> UsageCardConversations
                path.endsWith("/assistants") -> UsageCardAssistants
                path.endsWith("/usage/resets") -> """{"outcome":"reset"}"""
                else -> "{}"
            }

            respond(body, HttpStatusCode.OK, json)
        }
        val store = Store(MyceliumApi("https://mycelium.test", "token", engine), scopes.create())
        runBlocking { store.refresh() }
        prepare(store)
        setContent {
            MyceliumTheme(true) {
                CompositionLocalProvider(LocalTouch provides phone) {
                    Shell(store, UsageCardPlatform, Me("u", "sam@example.com", "Sam"), onSignOut = {}, initialRoute = initialRoute)
                }
            }
        }

        return usageRequests
    }

    private fun codexWithBankedResets() = AgentAccount("codex", "work@example.com", "device_auth", emptyList(), windows = listOf(UsageWindow("five_hour", 5.0)), resetCredits = ResetCredits(2))

    @Test
    fun anAccountOutOfCreditsSaysSoInTheUsagePanelTheAccountsTableAndItsOwnPage() {
        val outOfCredits = UsageCardNodes.replace(
            " {\"agent\":\"claude\",\"account\":\"quiet@example.org\"",
            " {\"agent\":\"codex\",\"account\":\"team@example.org\",\"method\":\"device_auth\",\"state\":\"signed_in\",\"out_of_credits\":true,\"usage_read_at\":\"2099-01-01T10:00:00Z\",\"windows\":[{\"name\":\"five_hour\",\"used_percent\":0.0,\"resets_at\":\"2099-01-01T15:00:00Z\"},{\"name\":\"seven_day\",\"used_percent\":16.0,\"resets_at\":\"2099-01-05T10:00:00Z\"}]},\n {\"agent\":\"claude\",\"account\":\"quiet@example.org\"",
        )
        showShell(nodes = outOfCredits, initialRoute = Route.Settings)

        hoverUsage()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Out of credits").fetchSemanticsNodes().isNotEmpty() }
        rule.onAllNodesWithText("16%").assertCountEquals(0)
        rule.onAllNodesWithText("0%").assertCountEquals(0)
        leaveUsage()

        rule.onNodeWithText("Accounts and nodes").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("team@example.org").fetchSemanticsNodes().isNotEmpty() }
        rule.onAllNodesWithText("Out of credits").assertCountEquals(1)
        rule.onAllNodesWithText("0% · 16%").assertCountEquals(0)

        rule.onNodeWithContentDescription("More for team@example.org").performClick()
        rule.onNodeWithText("Open").performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Usage history").fetchSemanticsNodes().isNotEmpty() }
        rule.onAllNodesWithText("Out of credits").assertCountEquals(1)
        rule.onAllNodesWithText("16% used").assertCountEquals(0)
    }

    @Test
    fun anAnthropicProviderIsOneRowWithTodayAndTheMonthSoFar() {
        val provider = ModelProviderUsage("p1", "Anthropic", "2099-01-01T10:00:00Z", apiCost = ApiCost(6.4, 142.18, 1_200_000))

        rule.setContent { MyceliumTheme(true) { UsageCard(emptyList(), providers = listOf(provider)) } }

        rule.onNodeWithText("Anthropic").assertIsDisplayed()
        rule.onNodeWithText("$6.40").assertIsDisplayed()
        rule.onNodeWithText("today").assertIsDisplayed()
        rule.onNodeWithText("$142.18").assertIsDisplayed()
        rule.onNodeWithContentDescription("Anthropic. Today $6.40 and 1.2M tokens. So far this month $142.18.").assertExists()
    }

    @Test
    fun anAnthropicProviderWhoseAdminKeyWasRefusedSaysSo() {
        rule.setContent { MyceliumTheme(true) { UsageCard(emptyList(), providers = listOf(ModelProviderUsage("p1", "Anthropic", status = "refused"))) } }

        rule.onNodeWithText("Admin key refused").assertIsDisplayed()
    }

    @Test
    fun aProviderNothingHasBeenReadFromSaysNotReportedYet() {
        rule.setContent { MyceliumTheme(true) { UsageCard(emptyList(), providers = listOf(ModelProviderUsage("p1", "Anthropic"))) } }

        rule.onNodeWithText("Not reported yet").assertIsDisplayed()
    }

    @Test
    fun anOpenRouterKeyWithOnlyATotalShowsTheTotalInTheSameRow() {
        rule.setContent {
            MyceliumTheme(true) {
                UsageCard(emptyList(), providers = listOf(ModelProviderUsage("p1", "OpenRouter", spend = OpenRouterSpend(total = 2.39))))
            }
        }

        rule.onNodeWithText("OpenRouter").assertIsDisplayed()
        rule.onNodeWithText("OpenRouter: OpenRouter").assertDoesNotExist()
        rule.onNodeWithText("$2.39").assertIsDisplayed()
    }

    @Test
    fun theHeaderSaysHowLongAgoTheOldestReadingWasOnceForTheWholeCard() {
        val window = UsageWindow("seven_day", 17.0, resetsAt = "2099-01-07T10:00:00Z")
        val old = AgentAccount("codex", "work@example.com", "oauth_token", emptyList(), windows = listOf(window), usageReadAt = "2026-10-25T10:00:00Z")
        val recent = AgentAccount("codex", "sam@example.org", "oauth_token", emptyList(), windows = listOf(window), usageReadAt = "2099-01-01T10:00:00Z")

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(old to false, recent to false)) } }

        rule.onAllNodes(hasText("Updated", substring = true)).fetchSemanticsNodes().let { assertEquals(1, it.size) }
        rule.onNodeWithText("ago", substring = true).assertIsDisplayed()
    }

    @Test
    fun aWindowRowUsesShortLabelsAndHasAFullAccessibleDescription() {
        val resets = (kotlin.time.Clock.System.now() + 3.days).toString()
        val window = UsageWindow("seven_day", 71.0, resetsAt = resets, ratePerHour = 1.0, runsOutAt = (kotlin.time.Clock.System.now() + 1.days).toString())
        val account = AgentAccount("claude", "work@example.com", "oauth_token", emptyList(), windows = listOf(window))

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to false)) } }

        rule.onNodeWithText("7d").assertIsDisplayed()
        rule.onNodeWithText("71%").assertIsDisplayed()
        rule.onNode(hasContentDescription("Weekly window, 71% used, at this rate runs out in", substring = true)).assertExists()
    }

    @Test
    fun aMistralVibeAccountShowsItsMonthlyAllowanceWithItsPlan() {
        val resets = (kotlin.time.Clock.System.now() + 12.days).toString()
        val account = AgentAccount("vibe", "default", "browser", emptyList(), windows = listOf(UsageWindow("monthly", 37.5, resetsAt = resets)), plan = "Pro, pay-as-you-go on")

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to false)) } }

        rule.onNodeWithText("mo").assertIsDisplayed()
        rule.onNodeWithText("38%").assertIsDisplayed()
        rule.onNode(hasContentDescription("Monthly allowance, 38% used", substring = true)).assertExists()
        rule.onNodeWithText("Pro, pay-as-you-go on").assertIsDisplayed()
    }

    @Test
    fun aMistralVibeAccountThatCannotSeeItsUsageSaysSoInsteadOfAWindow() {
        val account = AgentAccount("vibe", "team", "browser", emptyList(), plan = "Team", usageNote = "This Mistral account cannot see its usage.")

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to false)) } }

        rule.onNodeWithText("Team, usage hidden").assertIsDisplayed()
        rule.onNode(hasContentDescription("This Mistral account cannot see its usage.")).assertExists()
        rule.onAllNodesWithText("This Mistral account cannot see its usage.").assertCountEquals(0)
    }

    @Test
    fun aNarrowCardKeepsFullPercentAndResetTextAndAlignsThePercentColumn() {
        val now = kotlin.time.Clock.System.now()
        val full = AgentAccount("claude", "sam@example.com", "oauth_token", emptyList(), windows = listOf(
            UsageWindow("five_hour", 100.0, resetsAt = (now + 3.hours + 4.minutes + 30.seconds).toString()),
            UsageWindow("seven_day", 71.0, resetsAt = (now + 23.hours + 59.minutes + 30.seconds).toString(), ratePerHour = 1.0, runsOutAt = (now + 10.hours).toString()),
        ))
        val low = AgentAccount("codex", "alex@example.org", "oauth_token", emptyList(), windows = listOf(UsageWindow("five_hour", 7.0, resetsAt = (now + 2.hours + 5.minutes + 30.seconds).toString())))

        rule.setContent { MyceliumTheme(true) { Box(Modifier.width(268.dp)) { UsageCard(listOf(full to false, low to false)) } } }

        val laidOut = { text: String ->
            val results = mutableListOf<TextLayoutResult>()

            rule.onNodeWithText(text).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!.invoke(results)

            results.single()
        }

        assertEquals("100%".length, laidOut("100%").getLineEnd(0, visibleEnd = true), "100% is truncated")
        assertEquals("23h 59m".length, laidOut("23h 59m").getLineEnd(0, visibleEnd = true), "23h 59m is truncated")
        assertEquals("3h 04m".length, laidOut("3h 04m").getLineEnd(0, visibleEnd = true), "3h 04m is truncated")
        assertEquals(rule.onNodeWithText("100%").getUnclippedBoundsInRoot().right, rule.onNodeWithText("7%").getUnclippedBoundsInRoot().right)
        rule.onRoot().save("usage-card-narrow-full-percent")
    }

    @Test
    fun theOpenChatsAccountShowsThisChatAsMutedTextOnItsSecondRow() {
        val windows = listOf(UsageWindow("five_hour", 40.0, resetsAt = "2099-01-01T22:30:00Z"), UsageWindow("seven_day", 10.0, resetsAt = "2099-01-05T10:00:00Z"))
        val account = AgentAccount("claude", "work@example.com", "oauth_token", emptyList(), windows = windows)

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to true)) } }

        val first = rule.onNodeWithText("5h").getUnclippedBoundsInRoot().top
        val second = rule.onNodeWithText("7d").getUnclippedBoundsInRoot().top

        rule.onNodeWithText("This chat").assertIsDisplayed()
        assertEquals(18.dp, second - first, 1.dp)
    }

    @Test
    fun theUseResetButtonNamesTheAccountItResets() {
        rule.setContent { MyceliumTheme(true) { ResettableUsageCard(listOf(codexWithBankedResets() to false), { _, _, _ -> "reset" }) } }

        rule.onNodeWithContentDescription("Use a banked reset for work@example.com").assertIsDisplayed()
    }

    @Test
    fun aCodexAccountWithBankedResetsShowsTheCountAndNextExpiry() {
        val credits = ResetCredits(2, listOf(ResetCredit("a", "2099-11-14T09:00:00Z")))
        val account = AgentAccount("codex", "work@example.com", "device_auth", emptyList(), windows = listOf(UsageWindow("five_hour", 5.0)), resetCredits = credits)

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to false)) } }

        rule.onNodeWithText("2 banked, expires 14 Nov").assertIsDisplayed()
    }

    @Test
    fun anAccountWithNoBankedResetsHasNoUseResetButton() {
        val account = AgentAccount("codex", "work@example.com", "device_auth", emptyList(), windows = listOf(UsageWindow("five_hour", 5.0)), resetCredits = ResetCredits(0))

        rule.setContent { MyceliumTheme(true) { ResettableUsageCard(listOf(account to false), { _, _, _ -> "reset" }) } }

        rule.onNodeWithText("Use reset").assertDoesNotExist()
        rule.onNodeWithText("banked", substring = true).assertDoesNotExist()
    }

    @Test
    fun useResetAsksFirstAndCancelSpendsNothing() {
        val calls = mutableListOf<String>()

        rule.setContent { MyceliumTheme(true) { ResettableUsageCard(listOf(codexWithBankedResets() to false), { _, key, _ -> calls.add(key); "reset" }) } }
        rule.onNodeWithText("Use reset").performClick()

        rule.onNodeWithText("Use a banked reset?").assertIsDisplayed()
        rule.onNodeWithText("Cancel").performClick()

        rule.onNodeWithText("Use a banked reset?").assertDoesNotExist()
        assertEquals(emptyList(), calls)
    }

    @Test
    fun confirmingUseResetCallsItOnceAndShowsTheOutcome() {
        val calls = mutableListOf<String>()

        rule.setContent { MyceliumTheme(true) { ResettableUsageCard(listOf(codexWithBankedResets() to false), { _, key, _ -> calls.add(key); "reset" }) } }
        rule.onNodeWithText("Use reset").performClick()
        rule.onAllNodesWithText("Use reset").onLast().performClick()
        rule.waitUntil { rule.onAllNodesWithText("Reset used.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(1, calls.size)
        rule.onNodeWithText("Use a banked reset?").assertDoesNotExist()
    }

    @Test
    fun aFailedUseResetShowsWhyAndRetriesWithTheSameKey() {
        val keys = mutableListOf<String>()

        rule.setContent {
            MyceliumTheme(true) {
                ResettableUsageCard(listOf(codexWithBankedResets() to false), { _, key, _ -> keys.add(key); if (keys.size == 1) error("Codex did not answer.") else "reset" })
            }
        }
        rule.onNodeWithText("Use reset").performClick()
        rule.onAllNodesWithText("Use reset").onLast().performClick()
        rule.waitUntil { rule.onAllNodesWithText("Codex did not answer.").fetchSemanticsNodes().isNotEmpty() }
        rule.onAllNodesWithText("Use reset").onLast().performClick()
        rule.waitUntil { rule.onAllNodesWithText("Reset used.").fetchSemanticsNodes().isNotEmpty() }

        assertEquals(2, keys.size)
        assertEquals(keys[0], keys[1])
    }

    @Test
    fun aWindowBarSaysWhereAnEvenPaceWouldBe() {
        val resets = (kotlin.time.Clock.System.now() + 150.minutes).toString()
        val account = AgentAccount("claude", "work@example.com", "oauth_token", emptyList(), windows = listOf(UsageWindow("five_hour", 5.0, resetsAt = resets)))

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to false)) } }

        rule.onNode(hasContentDescription("5-hour window, 5% used, resets ", substring = true) and hasContentDescription("even pace 50%", substring = true)).assertExists()
    }

    @Test
    fun aFullWeeklyWindowHidesTheFiveHourWindow() {
        val windows = listOf(UsageWindow("five_hour", 5.0, resetsAt = "2099-01-01T15:00:00Z"), UsageWindow("seven_day", 100.0, resetsAt = "2099-01-03T10:00:00Z"))
        val account = AgentAccount("claude", "work@example.com", "oauth_token", emptyList(), windows = windows)

        rule.setContent { MyceliumTheme(true) { UsageCard(listOf(account to false)) } }

        rule.onNodeWithText("7d").assertIsDisplayed()
        rule.onNodeWithText("5h").assertDoesNotExist()
    }

    @Test
    fun aBarAtNinetyPercentOrMoreIsRed() {
        var failed = Color.Unspecified

        rule.setContent {
            MyceliumTheme(true) {
                failed = MyTheme.colors.statusFailed
                Box(Modifier.width(200.dp)) {
                    Meter(98, "Weekly window 98% used")
                }
            }
        }

        val image = rule.onNodeWithContentDescription("Weekly window 98% used").captureToImage().toPixelMap()

        assertEquals(failed, image[image.width / 2, image.height / 2])
    }

    @Test
    fun theProviderTheChatUsesComesBeforeTheAccounts() {
        val account = AgentAccount("claude", "work@example.com", "oauth_token", emptyList(), windows = listOf(UsageWindow("five_hour", 40.0)))

        rule.setContent {
            MyceliumTheme(true) {
                UsageCard(listOf(account to false), providers = listOf(ModelProviderUsage("p1", "Work key", spend = OpenRouterSpend(total = 1.0))), currentProviderId = "p1")
            }
        }

        val providerTop = rule.onNodeWithText("OpenRouter: Work key").getUnclippedBoundsInRoot().top
        val accountTop = rule.onNodeWithText("example.com").getUnclippedBoundsInRoot().top

        assertTrue(providerTop < accountTop)
    }

    @Test
    fun anUnusedKeyShowsZeroSpendAndNoUpdatedTime() {
        rule.setContent {
            MyceliumTheme(true) {
                UsageCard(emptyList(), providers = listOf(ModelProviderUsage("p1", "Unused key", spend = OpenRouterSpend(total = 0.0))))
            }
        }

        rule.onNodeWithText("$0.00").assertIsDisplayed()
        rule.onAllNodes(hasText("Updated", substring = true)).fetchSemanticsNodes().let { assertEquals(0, it.size) }
    }

    @Test
    fun openRouterKeySpendAppearsAlongsideAccountUsage() {
        val requests = showShell(openRouter = true, failAfterFirst = true)
        assertEquals(0, requests.get())
        hoverUsage()
        rule.waitUntil { rule.onAllNodes(hasText("OpenRouter: Work key")).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("$0.13").assertIsDisplayed()
        rule.onNodeWithText("$8.50").assertIsDisplayed()
        rule.onNodeWithText("Updated", substring = true).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("No account has reported usage yet.").assertDoesNotExist()

        leaveUsage()
        hoverUsage()
        rule.waitUntil { requests.get() == 2 }
        rule.onNodeWithText("OpenRouter: Work key").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("$8.50").assertIsDisplayed()
    }

    @Test
    fun hoveringTheUsageBarsOpensACardOfAccountsWithUsageByDomainWithTheOpenChatsAccountFirst() {
        showShell()

        rule.onNodeWithText("This chat").assertDoesNotExist()

        hoverUsage()

        rule.onNodeWithText("This chat").assertIsDisplayed()
        rule.onNodeWithText("40%").assertIsDisplayed()

        val thisChatTop = rule.onNodeWithText("This chat").getUnclippedBoundsInRoot().top
        val annTop = rule.onNodeWithText("example.net").getUnclippedBoundsInRoot().top

        assertTrue(thisChatTop < annTop)
        rule.onNodeWithText("ann@example.net").assertDoesNotExist()
        rule.onNodeWithText("example.org").assertDoesNotExist()
        rule.onNodeWithText("Usage unknown").assertDoesNotExist()

        leaveUsage()

        rule.onNodeWithText("This chat").assertDoesNotExist()
    }

    @Test
    fun anAssistantsChatShowsItsAccountAsThisChat() {
        showShell(initialRoute = Route.Assistant("as1"))

        hoverUsage()

        rule.onNodeWithText("This chat").assertIsDisplayed()
    }

    @Test
    fun theUsageCardOpensBesideTheRailWhileTheBreakReminderStaysInTheSidebar() {
        showShell(prepare = { store ->
            store.wellness.advanceClock(0, null, working = true)
            store.wellness.advanceClock(51 * 60_000L, null, working = true)
        })

        hoverUsage()
        val usage = rule.onNode(hasText("Usage") and isHeading()).getUnclippedBoundsInRoot()
        val bars = rule.onNodeWithContentDescription("Usage").getUnclippedBoundsInRoot()

        assertTrue(usage.left >= bars.right, "$usage is not beside $bars")
        rule.onNodeWithText("Start break").assertExists()
    }

    @Test
    fun clickingTheUsageBarsOpensUsageHistory() {
        showShell()

        rule.onNodeWithContentDescription("Usage").performClick()

        rule.waitUntil(5_000) { rule.onAllNodesWithText("Usage history").fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun theUsageBarsAnnounceEachAccountsFiveHourUse() {
        showShell()

        rule.onNode(hasContentDescription("Usage") and SemanticsMatcher("announces five-hour use") { it.config.getOrNull(SemanticsProperties.StateDescription)?.contains("% of 5 hours") == true }).assertExists()
    }

    @Test
    fun movingFocusIntoTheUseResetConfirmationKeepsItOpenAndConfirmingUsesTheReset() {
        showShell(nodes = UsageCardNodesWithBankedResets)

        hoverUsage()
        rule.onNodeWithContentDescription("Use a banked reset for team@example.org").performClick()
        leaveUsage()
        rule.onNodeWithText("Cancel").requestFocus()
        rule.mainClock.advanceTimeBy(1_000)
        rule.waitForIdle()

        rule.onNodeWithText("Use a banked reset?").assertIsDisplayed()

        rule.onAllNodesWithText("Use reset").onLast().performClick()
        rule.waitUntil(5_000) { rule.onAllNodesWithText("Use a banked reset?").fetchSemanticsNodes().isEmpty() }
        hoverUsage()

        rule.onNodeWithText("Reset used.").assertIsDisplayed()
    }

    @Test
    fun hoveringTheUsageBarsMovesNothingElseInTheRail() {
        showShell()
        val others = listOf("Wellness & Learning", "Activity", "Settings")
        val before = others.map { rule.onNodeWithContentDescription(it).getUnclippedBoundsInRoot() }

        hoverUsage()
        rule.onNodeWithText("This chat").assertIsDisplayed()

        assertEquals(before, others.map { rule.onNodeWithContentDescription(it).getUnclippedBoundsInRoot() })
    }

    @Test
    fun onAPhoneTappingUsageOpensTheCardInASheetWhoseArrowOpensUsageHistory() = runDesktopComposeUiTest(width = 390, height = 844) {
        showShell(phone = true, setContent = { setContent(it) })
        tapUsageInTheDrawer()

        onNode(hasText("Usage") and isHeading()).assertIsDisplayed()
        onNodeWithText("This chat").assertIsDisplayed()
        onAllNodes(isRoot()).onLast().save("phone-usage-sheet")

        onNodeWithContentDescription("Usage history").performClick()

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("Usage history").fetchSemanticsNodes().isNotEmpty() }
        assertEquals(0, onAllNodesWithText("This chat").fetchSemanticsNodes().size)
    }

    @Test
    fun swipingTheUsageSheetDownClosesIt() = runDesktopComposeUiTest(width = 390, height = 844) {
        showShell(phone = true, setContent = { setContent(it) })
        tapUsageInTheDrawer()

        onNodeWithText("This chat").performTouchInput { swipeDown(startY = centerY, endY = centerY + 400f) }

        waitUntil(timeoutMillis = 5_000) { onAllNodesWithText("This chat").fetchSemanticsNodes().isEmpty() }
    }

    private fun ComposeUiTest.tapUsageInTheDrawer() {
        onNodeWithContentDescription("Conversations").performClick()
        waitForIdle()
        onNodeWithContentDescription("Usage").performClick()
        waitForIdle()
    }

    private fun hoverUsage() {
        rule.onNodeWithContentDescription("Usage").performMouseInput { moveTo(center) }
        rule.waitForIdle()
    }

    private fun leaveUsage() {
        rule.onNodeWithContentDescription("Usage").performMouseInput { exit() }
        rule.mainClock.advanceTimeBy(1_000)
        rule.waitForIdle()
    }
}

private fun Float.toDp(rule: ComposeContentTestRule): Dp = with(rule.density) { this@toDp.toDp() }

private fun assertEquals(expected: Dp, actual: Dp, tolerance: Dp) {
    assertTrue((expected - actual).value.let { kotlin.math.abs(it) } <= tolerance.value, "expected $expected, was $actual")
}

private fun androidx.compose.ui.test.SemanticsNodeInteraction.save(name: String) {
    val png = org.jetbrains.skia.Image.makeFromBitmap(captureToImage().asSkiaBitmap()).encodeToData(org.jetbrains.skia.EncodedImageFormat.PNG)!!.bytes
    val out = java.io.File("build/screens/$name.png")

    out.parentFile.mkdirs()
    out.writeBytes(png)
}

@Composable
internal fun ResettableUsageCard(accounts: List<Pair<AgentAccount, Boolean>>, onUseReset: suspend (AgentAccount, String, String?) -> String) {
    val resets = remember { UseResets() }

    UsageCard(accounts, resets = resets)
    UseResetDialog(resets, onUseReset)
}

private val UsageCardNodesWithBankedResets = UsageCardNodes.replace(
    " {\"agent\":\"claude\",\"account\":\"quiet@example.org\"",
    " {\"agent\":\"codex\",\"account\":\"team@example.org\",\"method\":\"device_auth\",\"state\":\"signed_in\",\"usage_read_at\":\"2099-01-01T10:00:00Z\",\"windows\":[{\"name\":\"five_hour\",\"used_percent\":5.0,\"resets_at\":\"2099-01-01T15:00:00Z\"}],\"reset_credits\":{\"available_count\":2}},\n {\"agent\":\"claude\",\"account\":\"quiet@example.org\"",
)
