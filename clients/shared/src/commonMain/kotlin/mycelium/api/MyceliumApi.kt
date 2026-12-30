package mycelium.api

import io.ktor.client.HttpClient
import io.ktor.client.call.body
import io.ktor.client.engine.HttpClientEngine
import io.ktor.client.network.sockets.ConnectTimeoutException
import io.ktor.client.plugins.HttpRequestRetry
import io.ktor.client.plugins.HttpTimeout
import io.ktor.client.plugins.cache.HttpCache
import io.ktor.client.plugins.onUpload
import io.ktor.client.plugins.contentnegotiation.ContentNegotiation
import io.ktor.client.plugins.websocket.WebSockets
import io.ktor.client.plugins.websocket.webSocket
import io.ktor.client.request.HttpRequestBuilder
import io.ktor.client.request.delete
import io.ktor.client.request.get
import io.ktor.client.request.header
import io.ktor.client.request.parameter
import io.ktor.client.request.patch
import io.ktor.client.request.post
import io.ktor.client.request.put
import io.ktor.client.request.setBody
import io.ktor.http.encodeURLParameter
import io.ktor.http.encodeURLPathPart
import io.ktor.client.statement.HttpResponse
import io.ktor.client.statement.bodyAsText
import io.ktor.http.ContentType
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpMethod
import io.ktor.http.isWebsocket
import io.ktor.http.HttpStatusCode
import io.ktor.http.contentType
import io.ktor.http.isSuccess
import io.ktor.serialization.kotlinx.json.json
import io.ktor.websocket.Frame
import io.ktor.websocket.readText
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.JsonArray
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.uuid.ExperimentalUuidApi
import kotlin.uuid.Uuid

private const val OlderUnknownRouteMessage = "That address was not found. Check the address and try again."
private const val UnknownRouteMessage = "This control plane does not offer that yet. Update it to the latest version of Mycelium, then try again."

@OptIn(ExperimentalUuidApi::class)
fun newClientId(): String = Uuid.random().toString()

suspend fun <T> reusingIdAfterDroppedConnection(request: suspend () -> T): T =
    try {
        request()
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (_: ConnectionLost) {
        request()
    } catch (rejected: ApiException) {
        throw rejected
    } catch (_: Exception) {
        request()
    }

const val ControlPlaneUnreachable = "Could not reach the control plane. Check your connection and try again."

open class ApiException(val status: Int, val code: String, override val message: String) : Exception(message)

class ConnectionLost : ApiException(0, "connection_lost", ControlPlaneUnreachable)

sealed interface DevicePoll {
    data object Pending : DevicePoll

    data class Approved(val token: DeviceTokenResponse) : DevicePoll

    data class Rejected(val code: String, val message: String) : DevicePoll
}

private const val StreamPingMillis = 20_000L

private const val CloseReasonWaitMillis = 1_000L

private const val RequestIdHeader = "x-request-id"

const val FellBehindCloseCode = 4000

class StreamClosed(val code: Int?, val reason: String) : Exception("The server closed the stream" + (code?.let { " with $it" } ?: "") + reason.takeIf { it.isNotEmpty() }?.let { ": $it" }.orEmpty())

private const val ConnectTimeoutMillis = 10_000L

private const val InFlightResendMillis = 1_000L

private const val InFlightResends = 60

private const val OutlineCollectionsLimit = 100

class MyceliumApi(
    val baseUrl: String,
    private val clientToken: String? = null,
    engine: HttpClientEngine? = null,
) {
    private val client: HttpClient =
        if (engine == null) {
            HttpClient { configure() }
        } else {
            HttpClient(engine) { configure() }
        }

    private fun io.ktor.client.HttpClientConfig<*>.configure() {
        install(ContentNegotiation) { json(MyceliumJson) }
        install(HttpTimeout) { connectTimeoutMillis = ConnectTimeoutMillis }
        install(HttpRequestRetry) {
            retryIf { _, _ -> false }
            retryOnExceptionIf(maxRetries = 1) { request, cause -> request.method == HttpMethod.Get && !request.url.protocol.isWebsocket() && cause !is CancellationException && cause !is ConnectTimeoutException }
            delayMillis { 0L }
        }
        install(HttpCache)
        install(WebSockets) { pingIntervalMillis = StreamPingMillis }
        acceptCompression()
        expectSuccess = false
    }

    private val root = baseUrl.trimEnd('/')

    private fun HttpRequestBuilder.authorise() {
        if (clientToken != null) {
            val bearer = if (clientToken.startsWith("myc_client_")) clientToken else "myc_client_$clientToken"
            header(HttpHeaders.Authorization, "Bearer $bearer")
        }
    }

    private fun HttpRequestBuilder.json(body: Any) {
        contentType(ContentType.Application.Json)

        if (body is JsonElement) {
            setBody(body.toString())
        } else {
            setBody(body)
        }
    }

    private suspend fun HttpResponse.ensureSuccess(): HttpResponse {
        if (status.isSuccess()) {
            return this
        }

        val parsed = runCatching { body<ErrorBody>() }.getOrNull()
        val unknownRoute = parsed?.error == "unknown_route" || (parsed?.error == "not_found" && parsed.message == OlderUnknownRouteMessage)

        throw ApiException(
            status = status.value,
            code = if (unknownRoute) "unknown_route" else parsed?.error ?: "unknown",
            message = if (unknownRoute) UnknownRouteMessage else parsed?.message ?: "The server answered with status ${status.value}. Try again in a moment.",
        )
    }

    private suspend fun reaching(request: suspend () -> HttpResponse): HttpResponse =
        try {
            request()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            throw ConnectionLost()
        }

    private suspend fun call(path: String, block: suspend (String) -> HttpResponse): HttpResponse =
        reaching { block("$root/api/v1$path") }.ensureSuccess()

    private suspend fun resent(path: String, block: suspend (String) -> HttpResponse): HttpResponse {
        repeat(InFlightResends) {
            try {
                return call(path, block)
            } catch (problem: ApiException) {
                if (problem.code != "request_in_flight") {
                    throw problem
                }
            }

            delay(InFlightResendMillis)
        }

        return call(path, block)
    }

    suspend fun workflows(): List<Workflow> = call("/workflows") { client.get(it) { authorise() } }.body()

    suspend fun workflow(id: String): Workflow = call("/workflows/$id") { client.get(it) { authorise() } }.body()

    suspend fun controlWorkflow(id: String, request: WorkflowControlRequest): Workflow = call("/workflows/$id/control") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun me(): Me = call("/me") { client.get(it) { authorise() } }.body()

    suspend fun version(): String = call("/version") { client.get(it) }.body<ServerVersion>().version

    suspend fun startDevice(request: DeviceRequest, returnTo: String? = null): DeviceResponse =
        call("/device") { client.post(it) { json(request); returnTo?.let { target -> parameter("return_to", target) } } }.body()

    suspend fun pollDevice(deviceCode: String): DevicePoll {
        val response = reaching { client.post("$root/api/v1/device/token") { json(DeviceTokenRequest(deviceCode)) } }

        if (response.status.isSuccess()) {
            return DevicePoll.Approved(response.body())
        }

        val parsed = runCatching { response.body<ErrorBody>() }.getOrNull()
        val code = parsed?.error ?: "unknown"

        if (code == "authorization_pending") {
            return DevicePoll.Pending
        }

        return DevicePoll.Rejected(code, parsed?.message ?: "The sign-in request failed. Start again.")
    }

    suspend fun pendingDevices(): List<PendingDevice> =
        call("/device") { client.get(it) { authorise() } }.body()

    suspend fun pendingDevice(userCode: String): PendingDevice =
        call("/device/$userCode") { client.get(it) { authorise() } }.body()

    suspend fun approveDevice(userCode: String) {
        call("/device/$userCode/approve") { client.post(it) { authorise() } }
    }

    suspend fun denyDevice(userCode: String) {
        call("/device/$userCode/deny") { client.post(it) { authorise() } }
    }

    suspend fun logout() {
        reaching { client.post("$root/auth/logout") { authorise() } }
    }

    suspend fun sessions(): List<SessionSummary> = call("/sessions") { client.get(it) { authorise() } }.body()

    suspend fun endSession(id: String, confirmCurrent: Boolean = false) {
        call("/sessions/$id") { client.delete(it) { authorise(); if (confirmCurrent) parameter("confirm_current", "true") } }
    }

    suspend fun activity(range: String): Activity =
        call("/activity") { client.get(it) { authorise(); parameter("range", range) } }.body()

    suspend fun usageHistory(range: String, account: String? = null): UsageHistory =
        call("/usage/history") { client.get(it) { authorise(); parameter("range", range); if (account != null) parameter("account", account) } }.body()

    suspend fun usageOf(id: String): ConversationUsage = call("/conversations/$id/usage") { client.get(it) { authorise() } }.body()

    suspend fun conversationUsage(): List<ActivityRow> = call("/activity/conversations") { client.get(it) { authorise() } }.body()

    suspend fun nodes(): List<NodeSummary> = call("/nodes") { client.get(it) { authorise() } }.body()

    suspend fun anyNodePick(projectId: String? = null): AnyNodePick =
        call("/nodes/any") { client.get(it) { authorise(); if (projectId != null) parameter("project_id", projectId) } }.body()

    suspend fun mintSshToken(nodeId: String): SshToken = call("/nodes/$nodeId/ssh-tokens") { client.post(it) { authorise() } }.body()

    suspend fun createJoinToken(name: String): JoinToken = call("/nodes/join-tokens") { client.post(it) { authorise(); json(CreateJoinTokenRequest(name)) } }.body()

    suspend fun drainNode(id: String, draining: Boolean) {
        call("/nodes/$id/drain") { client.post(it) { authorise(); json(DrainRequest(draining)) } }
    }

    suspend fun nodeWorkingCopies(id: String): List<NodeWorkingCopy> = call("/nodes/$id/working-copies") { client.get(it) { authorise() } }.body()

    suspend fun handOverAll(id: String) {
        call("/nodes/$id/hand-over") { client.post(it) { authorise() } }
    }

    suspend fun updateNodeSoftware(id: String) {
        call("/nodes/$id/update") { client.post(it) { authorise() } }
    }

    suspend fun createDirectory(nodeId: String, path: String, name: String): DirectoryEntry =
        call("/nodes/$nodeId/directories") { client.post(it) { authorise(); json(CreateDirectoryRequest(path, name)) } }.body()

    suspend fun directories(nodeId: String, path: String): Directories =
        call("/nodes/$nodeId/directories") { client.get(it) { authorise(); parameter("path", path) } }.body()

    suspend fun watchNode(id: String): NodeResources = call("/nodes/$id/watch") { client.post(it) { authorise() } }.body()

    suspend fun useReset(request: UseResetRequest): UseResetResponse = call("/usage/resets") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun addManualReset(request: AddManualResetRequest): ResetCredit = call("/usage/manual-resets") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun removeManualReset(id: String) {
        call("/usage/manual-resets/$id") { client.delete(it) { authorise() } }
    }

    suspend fun stopProcess(nodeId: String, pid: Int) {
        call("/nodes/$nodeId/processes/$pid/stop") { client.post(it) { authorise() } }
    }

    suspend fun updateNode(id: String, request: UpdateNodeRequest) {
        call("/nodes/$id") { client.patch(it) { authorise(); json(request) } }
    }

    suspend fun revokeNode(id: String) {
        call("/nodes/$id") { client.delete(it) { authorise() } }
    }

    suspend fun takeOverInstructions(nodeId: String) {
        call("/nodes/$nodeId/instructions/take-over") { client.post(it) { authorise() } }
    }

    suspend fun startLogin(nodeId: String, agent: String, method: String, account: String? = null): StartLoginResponse =
        call("/nodes/$nodeId/logins") { client.post(it) { authorise(); json(StartLoginRequest(agent, method, account)) } }.body()

    suspend fun loginInput(loginId: String, text: String) {
        call("/logins/$loginId/input") { client.post(it) { authorise(); json(LoginInputRequest(text)) } }
    }

    suspend fun stopLogin(loginId: String) {
        call("/logins/$loginId") { client.delete(it) { authorise() } }
    }

    suspend fun updateAgent(nodeId: String, agent: String): StartAgentUpdateResponse =
        call("/nodes/$nodeId/agents/$agent/update") { client.post(it) { authorise() } }.body()

    suspend fun signOutLogin(nodeId: String, agent: String, account: String) {
        call("/nodes/$nodeId/logins/$agent/${account.encodeURLPathPart()}/sign-out") { client.post(it) { authorise() } }
    }

    suspend fun removeLogin(nodeId: String, agent: String, account: String) {
        call("/nodes/$nodeId/logins/$agent/${account.encodeURLPathPart()}") { client.delete(it) { authorise() } }
    }

    suspend fun startTerminal(conversationId: String, cols: Int, rows: Int): StartTerminalResponse =
        call("/conversations/$conversationId/terminal") { client.post(it) { authorise(); json(StartTerminalRequest(cols, rows)) } }.body()

    suspend fun openTerminals(conversationId: String): List<OpenTerminal> =
        call("/conversations/$conversationId/terminals") { client.get(it) { authorise() } }.body()

    suspend fun terminalLayout(conversationId: String): SavedTerminalLayout =
        call("/conversations/$conversationId/terminal-layout") { client.get(it) { authorise() } }.body()

    suspend fun saveTerminalLayout(conversationId: String, layout: SavedTerminalLayout) {
        call("/conversations/$conversationId/terminal-layout") { client.put(it) { authorise(); json(layout) } }
    }

    suspend fun terminalInput(terminalId: String, data: String) {
        call("/terminals/$terminalId/input") { client.post(it) { authorise(); json(TerminalInputRequest(data)) } }
    }

    suspend fun resizeTerminal(terminalId: String, cols: Int, rows: Int) {
        call("/terminals/$terminalId/resize") { client.post(it) { authorise(); json(ResizeTerminalRequest(cols, rows)) } }
    }

    suspend fun stopTerminal(terminalId: String) {
        call("/terminals/$terminalId") { client.delete(it) { authorise() } }
    }

    suspend fun startEnvironment(conversationId: String, request: StartEnvironmentRequest = StartEnvironmentRequest()): Environment =
        call("/conversations/$conversationId/environment") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun lastEnvironmentNode(): LastEnvironmentNode =
        call("/environment/last-node") { client.get(it) { authorise() } }.body()

    suspend fun openEnvironmentApp(conversationId: String, app: String): Environment =
        call("/conversations/$conversationId/environment/apps") { client.post(it) { authorise(); json(OpenEnvironmentAppRequest(app)) } }.body()

    suspend fun focusEnvironmentWindow(conversationId: String, window: Long): Environment =
        call("/conversations/$conversationId/environment/windows/$window/focus") { client.post(it) { authorise() } }.body()

    suspend fun environmentStreamTicket(conversationId: String): String =
        call("/conversations/$conversationId/environment/stream-ticket") { client.post(it) { authorise() } }.body<JsonObject>()["ticket"]!!.jsonPrimitive.content

    suspend fun environment(conversationId: String): Environment? =
        try {
            call("/conversations/$conversationId/environment") { client.get(it) { authorise() } }.body<Environment>()
        } catch (gone: ApiException) {
            if (gone.status == 404) null else throw gone
        }

    suspend fun stopEnvironment(conversationId: String) {
        call("/conversations/$conversationId/environment") { client.delete(it) { authorise() } }
    }

    suspend fun takeOverEnvironment(conversationId: String): Environment =
        call("/conversations/$conversationId/environment/take-over") { client.post(it) { authorise() } }.body()

    suspend fun handBackEnvironment(conversationId: String): Environment =
        call("/conversations/$conversationId/environment/hand-back") { client.post(it) { authorise() } }.body()

    suspend fun stopBrowserTask(conversationId: String): Environment =
        call("/conversations/$conversationId/environment/browser-task/stop") { client.post(it) { authorise() } }.body()

    suspend fun environmentActions(conversationId: String): List<EnvironmentAction> =
        call("/conversations/$conversationId/environment/actions") { client.get(it) { authorise() } }.body()

    suspend fun checkEnvironment(nodeId: String): EnvironmentCapability? {
        val answer = call("/nodes/$nodeId/environment/check") { client.post(it) { authorise() } }.bodyAsText()

        return if (answer.isBlank()) null else MyceliumJson.decodeFromString(EnvironmentCapability.serializer(), answer)
    }

    suspend fun memories(query: String = ""): List<Memory> =
        call("/memories") { client.get(it) { authorise(); if (query.isNotBlank()) parameter("query", query.trim()) } }.body()

    suspend fun updateMemory(id: String, text: String): Memory =
        call("/memories/$id") { client.patch(it) { authorise(); json(UpdateMemoryRequest(text)) } }.body()

    suspend fun deleteMemory(id: String) {
        call("/memories/$id") { client.delete(it) { authorise() } }
    }

    suspend fun memoryBanks(): List<MemoryBank> = call("/memory-banks") { client.get(it) { authorise() } }.body()

    suspend fun createMemoryBank(request: SaveMemoryBankRequest): MemoryBank =
        call("/memory-banks") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun updateMemoryBank(id: String, request: SaveMemoryBankRequest): MemoryBank =
        call("/memory-banks/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun deleteMemoryBank(id: String) {
        call("/memory-banks/$id") { client.delete(it) { authorise() } }
    }

    suspend fun moveMemory(id: String, bankId: String?): Memory =
        call("/memories/$id/bank") { client.put(it) { authorise(); json(MoveMemoryRequest(bankId)) } }.body()

    suspend fun forges(): List<Forge> = call("/forges") { client.get(it) { authorise() } }.body()

    suspend fun connectForge(request: ConnectForgeRequest): Forge =
        call("/forges") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun replaceForgeToken(id: String, request: ReplaceForgeTokenRequest): Forge =
        call("/forges/$id/token") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun linkForgeMcp(id: String): Forge = call("/forges/$id/mcp") { client.post(it) { authorise() } }.body()

    suspend fun disconnectForge(id: String) {
        call("/forges/$id") { client.delete(it) { authorise() } }
    }

    suspend fun errorReporting(): ErrorReportingSettings = call("/error-reporting") { client.get(it) { authorise() } }.body()

    suspend fun updateErrorReporting(request: UpdateErrorReportingRequest) {
        call("/error-reporting") { client.put(it) { authorise(); json(request) } }
    }

    suspend fun setErrorReportingDsn(part: String, dsn: String) {
        call("/error-reporting/parts/$part") { client.put(it) { authorise(); json(SetErrorReportingDsnRequest(dsn)) } }
    }

    suspend fun removeErrorReportingDsn(part: String) {
        call("/error-reporting/parts/$part") { client.delete(it) { authorise() } }
    }

    suspend fun clientErrorReporting(part: String): ClientErrorReporting = call("/error-reporting/client?part=$part") { client.get(it) { authorise() } }.body()

    suspend fun glitchtipProjects(): List<GlitchtipProject> = call("/error-reporting/glitchtip-projects") { client.get(it) { authorise() } }.body()

    suspend fun createErrorReportRoute(request: CreateErrorReportRouteRequest): ErrorReportRoute =
        call("/error-reporting/routes") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun removeErrorReportRoute(id: String) {
        call("/error-reporting/routes/$id") { client.delete(it) { authorise() } }
    }

    suspend fun modelProviders(): List<ModelProvider> = call("/model-providers") { client.get(it) { authorise() } }.body()

    suspend fun decisionProviders(): List<DecisionProvider> = call("/decision-providers") { client.get(it) { authorise() } }.body()

    suspend fun createDecisionProvider(request: CreateDecisionProviderRequest): DecisionProvider =
        call("/decision-providers") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun updateDecisionProvider(id: String, request: PatchDecisionProviderRequest): DecisionProvider =
        call("/decision-providers/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun deleteDecisionProvider(id: String) {
        call("/decision-providers/$id") { client.delete(it) { authorise() } }
    }

    suspend fun testDecisionProvider(request: TestDecisionProviderRequest): DecisionProviderModels =
        call("/decision-providers/test") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun modelProviderUsage(): List<ModelProviderUsage> = call("/model-provider-usage") { client.get(it) { authorise() } }.body()

    suspend fun createModelProvider(request: CreateModelProviderRequest): ModelProvider =
        call("/model-providers") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun updateModelProvider(id: String, request: UpdateModelProviderRequest): ModelProvider =
        call("/model-providers/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun refreshModelProvider(id: String): ModelProvider =
        call("/model-providers/$id/refresh") { client.post(it) { authorise() } }.body()

    suspend fun chooseOpencodeProviders(ids: List<String>): List<ModelProvider> =
        call("/opencode/providers") { client.put(it) { authorise(); json(ChooseOpencodeProvidersRequest(ids)) } }.body()

    suspend fun deleteModelProvider(id: String) {
        call("/model-providers/$id") { client.delete(it) { authorise() } }
    }

    suspend fun chatToolServers(): List<ChatToolServer> = call("/chat-tool-servers") { client.get(it) { authorise() } }.body()

    suspend fun createChatToolServer(request: CreateChatToolServerRequest): ChatToolServer =
        call("/chat-tool-servers") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun startChatToolServerOAuth(request: StartChatToolServerOAuthRequest): OAuthStart =
        call("/chat-tool-servers/oauth") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun chatToolServerSignIn(id: String): OAuthSignInStatus? {
        val response = reaching { client.get("$root/integrations/oauth/$id") { authorise() } }

        if (response.status == HttpStatusCode.NotFound) {
            return null
        }

        return response.ensureSuccess().body()
    }

    suspend fun cancelChatToolServerSignIn(id: String) {
        reaching { client.delete("$root/integrations/oauth/$id") { authorise() } }
    }

    suspend fun startLastFmSignIn(id: String): OAuthStart =
        call("/chat-tool-servers/$id/lastfm-sign-in") { client.post(it) { authorise() } }.body()

    suspend fun signOutOfLastFm(id: String) {
        call("/chat-tool-servers/$id/lastfm-sign-in") { client.delete(it) { authorise() } }
    }

    suspend fun startFreeAgentSignIn(id: String): OAuthStart =
        call("/chat-tool-servers/$id/freeagent-sign-in") { client.post(it) { authorise() } }.body()

    suspend fun signOutOfFreeAgent(id: String) {
        call("/chat-tool-servers/$id/freeagent-sign-in") { client.delete(it) { authorise() } }
    }

    suspend fun patchChatToolServer(id: String, request: PatchChatToolServerRequest): ChatToolServer =
        call("/chat-tool-servers/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun refreshChatToolServer(id: String): ChatToolServer =
        call("/chat-tool-servers/$id/refresh") { client.post(it) { authorise() } }.body()

    suspend fun setIntegrationAccess(id: String, scope: AccessScope, allowed: Boolean): ChatToolServer =
        call("/chat-tool-servers/$id/access") { client.put(it) { authorise(); json(SetIntegrationAccessRequest(scope, allowed)) } }.body()

    suspend fun setAllIntegrationAccess(scope: AccessScope, allowed: Boolean): List<ChatToolServer> =
        call("/chat-tool-servers/access") { client.put(it) { authorise(); json(SetIntegrationAccessRequest(scope, allowed)) } }.body()

    suspend fun setIntegrationLimits(id: String, limits: GroupLimits): ChatToolServer =
        call("/chat-tool-servers/$id/limits") { client.put(it) { authorise(); json(limits) } }.body()

    suspend fun outlineCollections(server: String): List<OutlineCollection> =
        call("/integrations/$server/proxy/collections.list") { client.post(it) { authorise(); json(OutlineCollectionsRequest(OutlineCollectionsLimit)) } }.body<OutlineAnswer<OutlineCollection>>().data

    suspend fun outlineDocuments(server: String, collection: String): List<OutlineDocumentNode> =
        call("/integrations/$server/proxy/collections.documents") { client.post(it) { authorise(); json(OutlineCollectionRequest(collection)) } }.body<OutlineAnswer<OutlineDocumentNode>>().data

    suspend fun integrationCalls(server: String? = null, before: String? = null): List<IntegrationCall> =
        call("/integration-calls") { client.get(it) { authorise(); server?.let { value -> parameter("server", value) }; before?.let { value -> parameter("before", value) } } }.body()

    suspend fun probeChatToolServer(request: ProbeChatToolServerRequest): ChatToolServerProbe =
        call("/chat-tool-servers/probe") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun testChatToolServer(request: TestChatToolServerRequest): TestedChatToolServer =
        call("/chat-tool-servers/test") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun testCalendars(request: TestCalendarsRequest): TestedCalendars =
        call("/chat-tool-servers/caldav-test") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun testCoolify(request: AppsCredentialRequest): CoolifyTested =
        call("/chat-tool-servers/coolify-test") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun testTandoor(request: AppsCredentialRequest): TandoorTested =
        call("/chat-tool-servers/tandoor-test") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun coolifyOptions(id: String): CoolifyOptions = call("/chat-tool-servers/$id/coolify-options") { client.get(it) { authorise() } }.body()

    suspend fun setCoolifyTarget(id: String, request: CoolifyTargetRequest): ChatToolServer =
        call("/chat-tool-servers/$id/coolify-target") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun integrationCalendars(id: String): List<CalendarAccess> = call("/integrations/$id/calendars") { client.get(it) { authorise() } }.body()

    suspend fun integrationApiGrants(id: String): List<IntegrationApiGrant> = call("/chat-tool-servers/$id/api-access") { client.get(it) { authorise() } }.body()

    suspend fun deleteChatToolServer(id: String) {
        call("/chat-tool-servers/$id") { client.delete(it) { authorise() } }
    }

    suspend fun apps(): List<AppSummary> = call("/apps") { client.get(it) { authorise() } }.body<AppList>().apps

    suspend fun app(uuid: String): AppDetail = call("/apps/$uuid") { client.get(it) { authorise() } }.body()

    suspend fun appDeployments(uuid: String): List<AppDeployment> = call("/apps/$uuid/deployments") { client.get(it) { authorise() } }.body()

    suspend fun appDeployment(uuid: String): DeploymentProgress = call("/app-deployments/$uuid") { client.get(it) { authorise() } }.body()

    suspend fun appLogs(uuid: String, kind: String, deployment: String? = null, lines: Int = 200): AppLogs =
        call("/apps/$uuid/logs") {
            client.get(it) {
                authorise()
                parameter("kind", kind)
                parameter("lines", lines)
                deployment?.let { value -> parameter("deployment", value) }
            }
        }.body()

    suspend fun appEnvs(uuid: String): List<AppEnv> = call("/apps/$uuid/envs") { client.get(it) { authorise() } }.body()

    suspend fun putAppEnv(uuid: String, key: String, request: PutAppEnvRequest): AppEnv =
        call("/apps/$uuid/envs/${key.encodeURLPathPart()}") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun deleteAppEnv(uuid: String, key: String) {
        call("/apps/$uuid/envs/${key.encodeURLPathPart()}") { client.delete(it) { authorise() } }
    }

    suspend fun redeployApp(uuid: String): AppRedeployed = call("/apps/$uuid/redeploy") { client.post(it) { authorise() } }.body()

    suspend fun startApp(uuid: String) {
        call("/apps/$uuid/start") { client.post(it) { authorise() } }
    }

    suspend fun stopApp(uuid: String) {
        call("/apps/$uuid/stop") { client.post(it) { authorise() } }
    }

    suspend fun deleteApp(uuid: String) {
        call("/apps/$uuid") { client.delete(it) { authorise() } }
    }

    suspend fun repositories(forge: String? = null, organisation: String? = null, query: String = "", refresh: Boolean = false): Repositories =
        call("/repositories") {
            client.get(it) {
                authorise()
                if (refresh) parameter("refresh", "true")
                if (forge != null) parameter("forge", forge)
                if (organisation != null) parameter("organisation", organisation)
                if (query.isNotBlank()) parameter("q", query.trim())
            }
        }.body()

    suspend fun assistants(archived: Boolean = false): List<Assistant> =
        call("/assistants") { client.get(it) { authorise(); if (archived) parameter("archived", true) } }.body()

    suspend fun assistant(id: String): Assistant = call("/assistants/$id") { client.get(it) { authorise() } }.body()

    suspend fun assistantSessions(id: String): List<AssistantSession> = call("/assistants/$id/sessions") { client.get(it) { authorise() } }.body()

    suspend fun createAssistant(request: CreateAssistantRequest): Assistant =
        call("/assistants") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun patchAssistant(id: String, request: PatchAssistantRequest): Assistant =
        call("/assistants/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun uploadAssistantAvatar(id: String, mediaType: String, bytes: ByteArray): Assistant =
        call("/assistants/$id/avatar") {
            client.post(it) {
                authorise()
                contentType(ContentType.parse(mediaType))
                setBody(bytes)
            }
        }.body()

    suspend fun assistantFiles(id: String): List<AssistantFile> = call("/assistants/$id/files") { client.get(it) { authorise() } }.body()

    suspend fun assistantFile(id: String, path: String): String = call("/assistants/$id/files/${filePath(path)}") { client.get(it) { authorise() } }.body()

    suspend fun saveAssistantFile(id: String, path: String, text: String): AssistantFile =
        call("/assistants/$id/files/${filePath(path)}") { client.put(it) { authorise(); contentType(ContentType.Text.Plain); setBody(text) } }.body()

    suspend fun deleteAssistantFile(id: String, path: String) {
        call("/assistants/$id/files/${filePath(path)}") { client.delete(it) { authorise() } }
    }

    suspend fun setAssistantBackup(id: String, request: SetAssistantBackupRequest): Assistant =
        call("/assistants/$id/backup") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun clearAssistantBackup(id: String) {
        call("/assistants/$id/backup") { client.delete(it) { authorise() } }
    }

    suspend fun pullAssistantBackup(id: String): Assistant = call("/assistants/$id/backup/pull") { client.post(it) { authorise() } }.body()

    suspend fun assistantSecrets(id: String): List<AssistantSecret> = call("/assistants/$id/secrets") { client.get(it) { authorise() } }.body()

    suspend fun putAssistantSecret(id: String, name: String, request: PutAssistantSecretRequest): AssistantSecret =
        call("/assistants/$id/secrets/${name.encodeURLPathPart()}") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun deleteAssistantSecret(id: String, name: String) {
        call("/assistants/$id/secrets/${name.encodeURLPathPart()}") { client.delete(it) { authorise() } }
    }

    private fun filePath(path: String): String = path.split('/').joinToString("/") { it.encodeURLPathPart() }

    suspend fun promptAssistant(id: String, text: String, clientId: String? = null, model: ModelChoice? = null, nodeId: String? = null): Conversation =
        resent("/assistants/$id/prompt") { client.post(it) { authorise(); json(PromptRequest(text, clientId = clientId, model = model, nodeId = nodeId)) } }.body()

    suspend fun wellnessAssistant(): Assistant = call("/assistants/builtin/wellness") { client.get(it) { authorise() } }.body()

    suspend fun assistantActions(id: String): List<AssistantAction> = call("/assistants/$id/actions") { client.get(it) { authorise() } }.body()

    suspend fun createAssistantAction(id: String, request: SaveActionRequest): AssistantAction =
        call("/assistants/$id/actions") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun saveAssistantAction(id: String, actionId: String, request: SaveActionRequest): AssistantAction =
        call("/assistants/$id/actions/$actionId") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun deleteAssistantAction(id: String, actionId: String) {
        call("/assistants/$id/actions/$actionId") { client.delete(it) { authorise() } }
    }

    suspend fun resetAssistantAction(id: String, actionId: String): AssistantAction =
        call("/assistants/$id/actions/$actionId/reset") { client.post(it) { authorise() } }.body()

    suspend fun runAssistantAction(id: String, actionId: String, inputs: Map<String, String>): Conversation =
        call("/assistants/$id/actions/$actionId/run") { client.post(it) { authorise(); json(RunActionRequest(inputs)) } }.body()

    suspend fun actionProposals(id: String): List<ActionProposal> = call("/assistants/$id/action-proposals") { client.get(it) { authorise() } }.body()

    suspend fun approveActionProposal(id: String, proposalId: String, edited: SaveActionRequest? = null): AssistantAction =
        call("/assistants/$id/action-proposals/$proposalId/approve") { client.post(it) { authorise(); edited?.let { body -> json(body) } } }.body()

    suspend fun declineActionProposal(id: String, proposalId: String): ActionProposal =
        call("/assistants/$id/action-proposals/$proposalId/decline") { client.post(it) { authorise() } }.body()

    suspend fun assistantChanges(): List<AssistantChange> = call("/assistant-changes") { client.get(it) { authorise() } }.body()

    suspend fun approveAssistantChange(id: String): AssistantChange = call("/assistant-changes/$id/approve") { client.post(it) { authorise() } }.body()

    suspend fun declineAssistantChange(id: String): AssistantChange = call("/assistant-changes/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun undoAssistantChange(id: String): AssistantChange = call("/assistant-changes/$id/undo") { client.post(it) { authorise() } }.body()

    suspend fun clearAssistant(id: String): Assistant = call("/assistants/$id/clear") { client.post(it) { authorise() } }.body()

    suspend fun duty(id: String): Duty? = call("/assistants/$id/duty") { client.get(it) { authorise() } }.body()

    suspend fun putDuty(id: String, request: PutDutyRequest): Duty = call("/assistants/$id/duty") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun deleteDuty(id: String) {
        call("/assistants/$id/duty") { client.delete(it) { authorise() } }
    }

    suspend fun runDuty(id: String): Duty = call("/assistants/$id/duty/run") { client.post(it) { authorise() } }.body()

    suspend fun pauseDuty(id: String): Duty = call("/assistants/$id/duty/pause") { client.post(it) { authorise() } }.body()

    suspend fun resumeDuty(id: String): Duty = call("/assistants/$id/duty/resume") { client.post(it) { authorise() } }.body()

    suspend fun withdrawDutyDocker(id: String): Duty = call("/assistants/$id/duty/docker") { client.delete(it) { authorise() } }.body()

    suspend fun dutyResults(id: String): List<DutyResult> = call("/assistants/$id/duty/results") { client.get(it) { authorise() } }.body()

    suspend fun pickUpResult(id: String, issueId: String, request: PickUpRequest): Conversation =
        call("/assistants/$id/duty/results/$issueId/pick-up") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun teamRoles(): List<TeamRole> = call("/team-roles") { client.get(it) { authorise() } }.body()

    suspend fun swarm(): Swarm = call("/swarm") { client.get(it) { authorise() } }.body()

    suspend fun swarmPosts(before: String? = null): List<SwarmPost> = call("/swarm/posts") { client.get(it) { authorise(); before?.let { parameter("before", it) } } }.body()

    suspend fun postToSwarm(request: NewSwarmPost): SwarmPost = call("/swarm/posts") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun stopSwarmAgent(id: String) {
        call("/swarm/agents/$id/stop") { client.post(it) { authorise() } }
    }

    suspend fun swarmUsage(): SwarmUsage = call("/swarm/usage") { client.get(it) { authorise() } }.body()

    suspend fun swarmHistory(): SwarmHistory = call("/swarm/history") { client.get(it) { authorise() } }.body()

    suspend fun createOverseer(): Assistant = call("/swarm/overseer") { client.post(it) { authorise() } }.body()

    suspend fun swarmSettings(): SwarmSettings = call("/settings/swarm") { client.get(it) { authorise() } }.body()

    suspend fun putSwarmSettings(request: SwarmSettings): SwarmSettings = call("/settings/swarm") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun groups(): List<Group> = call("/groups") { client.get(it) { authorise() } }.body()

    suspend fun createGroup(name: String, icon: String? = null): Group =
        call("/groups") { client.post(it) { authorise(); json(GroupRequest(name, icon)) } }.body()

    suspend fun renameGroup(id: String, name: String, icon: String? = null): Group =
        call("/groups/$id") { client.patch(it) { authorise(); json(GroupRequest(name, icon)) } }.body()

    suspend fun saveGroupHours(id: String, hours: Hours): Group =
        call("/groups/$id/hours") { client.put(it) { authorise(); json(hours) } }.body()

    suspend fun openGroup(id: String, reason: String): GroupOpening =
        call("/groups/$id/open") { client.post(it) { authorise(); json(OpenGroupRequest(reason)) } }.body()

    suspend fun closeGroupOpening(id: String) {
        call("/groups/$id/open") { client.delete(it) { authorise() } }
    }

    suspend fun deleteGroup(id: String) {
        call("/groups/$id") { client.delete(it) { authorise() } }
    }

    suspend fun addGroupFolder(groupId: String, prefix: String, nodeId: String?): GroupFolder =
        call("/groups/$groupId/folders") { client.post(it) { authorise(); json(GroupFolderRequest(prefix, nodeId)) } }.body()

    suspend fun removeGroupFolder(groupId: String, folderId: String) {
        call("/groups/$groupId/folders/$folderId") { client.delete(it) { authorise() } }
    }

    suspend fun setProjectGroup(projectId: String, groupId: String?): Project =
        call("/projects/$projectId") { client.patch(it) { authorise(); json(PatchProjectRequest(groupId)) } }.body()

    suspend fun setProjectIcon(projectId: String, icon: String?): Project =
        call("/projects/$projectId") { client.patch(it) { authorise(); json(PatchProjectRequest(icon = icon, clearIcon = icon == null)) } }.body()

    suspend fun setProjectTestCommand(projectId: String, testCommand: String): Project =
        call("/projects/$projectId") { client.patch(it) { authorise(); json(PatchProjectRequest(testCommand = testCommand)) } }.body()

    suspend fun setProjectSync(projectId: String, limitBytes: Long? = null, leftOut: List<String>? = null): Project =
        call("/projects/$projectId") { client.patch(it) { authorise(); json(PatchProjectRequest(syncLimitBytes = limitBytes, syncLeftOut = leftOut)) } }.body()

    suspend fun archiveProject(projectId: String, archived: Boolean): Project =
        call("/projects/$projectId") { client.patch(it) { authorise(); json(PatchProjectRequest(archived = archived)) } }.body()

    suspend fun removeProject(projectId: String) {
        call("/projects/$projectId") { client.delete(it) { authorise() } }
    }

    suspend fun uploadProjectAvatar(projectId: String, mediaType: String, bytes: ByteArray): Project =
        call("/projects/$projectId/avatar") {
            client.post(it) {
                authorise()
                contentType(ContentType.parse(mediaType))
                setBody(bytes)
            }
        }.body()

    suspend fun extensions(): Extensions = call("/extensions") { client.get(it) { authorise() } }.body()

    suspend fun saveExtensions(extensions: Extensions): Extensions =
        call("/extensions") { client.put(it) { authorise(); json(extensions) } }.body()

    suspend fun experiments(): Experiments = call("/experiments") { client.get(it) { authorise() } }.body()

    suspend fun saveExperiments(experiments: Experiments): Experiments =
        call("/experiments") { client.put(it) { authorise(); json(experiments) } }.body()

    suspend fun usageLimitSetting(): UsageLimitSetting = call("/usage-limit") { client.get(it) { authorise() } }.body()

    suspend fun saveUsageLimitSetting(setting: UsageLimitSetting): UsageLimitSetting =
        call("/usage-limit") { client.put(it) { authorise(); json(setting) } }.body()

    suspend fun agentSettings(): AgentSettings = call("/agent-settings") { client.get(it) { authorise() } }.body()

    suspend fun saveAgentSettings(request: SaveAgentSettingsRequest): AgentSettings =
        call("/agent-settings") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun setAccountMode(request: SetAccountModeRequest) {
        call("/agent-settings/account-mode") { client.put(it) { authorise(); json(request) } }
    }

    suspend fun accountPrices(): List<AccountPrice> = call("/account-prices") { client.get(it) { authorise() } }.body()

    suspend fun setAccountPrice(request: SetAccountPriceRequest) {
        call("/account-prices") { client.put(it) { authorise(); json(request) } }
    }

    suspend fun wellnessSettings(): WellnessSettings = call("/wellness/settings") { client.get(it) { authorise() } }.body()

    suspend fun saveWellnessSettings(settings: WellnessSettings): WellnessSettings =
        call("/wellness/settings") { client.put(it) { authorise(); json(settings) } }.body()

    suspend fun wellnessOverview(days: Int = 7): WellnessOverview = call("/wellness/overview?days=$days") { client.get(it) { authorise() } }.body()

    suspend fun activityDay(date: String? = null): ActivityDay = call("/wellness/activity/day" + (date?.let { "?date=$it" } ?: "")) { client.get(it) { authorise() } }.body()

    suspend fun activityHours(days: Int = 7): ActivityHours = call("/wellness/activity/hours?days=$days") { client.get(it) { authorise() } }.body()

    suspend fun wellnessHeartbeat(beat: WellnessHeartbeat) {
        call("/wellness/heartbeat") { client.post(it) { authorise(); json(beat) } }
    }

    suspend fun startWellnessBreak(minutes: Int): WellnessBreak =
        call("/wellness/breaks") { client.post(it) { authorise(); json(StartBreakRequest(minutes)) } }.body()

    suspend fun endWellnessBreak() {
        call("/wellness/breaks/current") { client.delete(it) { authorise() } }
    }

    suspend fun saveBreakNote(id: String, note: String): WellnessBreak =
        call("/wellness/breaks/$id/note") { client.put(it) { authorise(); json(BreakNoteRequest(note)) } }.body()

    suspend fun recordPuzzleResult(puzzle: String, result: PuzzleResult) {
        call("/wellness/puzzles/$puzzle/today") { client.put(it) { authorise(); json(result) } }
    }

    suspend fun learned(limit: Int = 5): List<LearnedItem> = call("/wellness/learned?limit=$limit") { client.get(it) { authorise() } }.body()

    suspend fun puzzles(days: Int = 366): List<PuzzleSummary> = call("/wellness/puzzles?days=$days") { client.get(it) { authorise() } }.body()

    suspend fun wordleGame(): WordleGame = call("/wellness/puzzles/wordle/game") { client.get(it) { authorise() } }.body()

    suspend fun guessWordle(word: String): WordleGame = call("/wellness/puzzles/wordle/guesses") { client.post(it) { authorise(); json(WordleGuessRequest(word)) } }.body()

    suspend fun connectionsGame(): ConnectionsGame = call("/wellness/puzzles/connections/game") { client.get(it) { authorise() } }.body()

    suspend fun guessConnections(words: List<String>): ConnectionsGuessAnswer = call("/wellness/puzzles/connections/guesses") { client.post(it) { authorise(); json(ConnectionsGuessRequest(words)) } }.body()

    suspend fun holdQuietly(kind: String, subject: String, groupId: String?) {
        call("/wellness/holds") { client.post(it) { authorise(); json(HoldRequest(kind, subject, groupId)) } }
    }

    suspend fun reflections(): List<Reflection> = call("/reflections") { client.get(it) { authorise() } }.body()

    suspend fun patchReflection(id: String, request: PatchReflectionRequest): Reflection =
        call("/reflections/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun redraftReflection(id: String): RedraftReflection = call("/reflections/$id/redraft") { client.post(it) { authorise() } }.body()

    suspend fun skills(hidden: Boolean = false): List<Skill> = call("/skills?hidden=$hidden") { client.get(it) { authorise() } }.body()

    suspend fun hideSkill(skill: Skill) {
        call("/skills/hidden") { client.put(it) { authorise(); json(HiddenSkillRequest(skill.kind, skill.name)) } }
    }

    suspend fun unhideSkill(skill: Skill) {
        call("/skills/hidden") { client.delete(it) { authorise(); json(HiddenSkillRequest(skill.kind, skill.name)) } }
    }

    suspend fun exercises(): List<Exercise> = call("/exercises") { client.get(it) { authorise() } }.body()

    suspend fun suggestedExercises(): List<Exercise> = call("/exercises/suggested") { client.get(it) { authorise() } }.body()

    suspend fun startExercise(id: String): Exercise = call("/exercises/$id/start") { client.post(it) { authorise() } }.body()

    suspend fun exerciseNotNow(id: String): Exercise = call("/exercises/$id/not-now") { client.post(it) { authorise() } }.body()

    suspend fun runExerciseTests(id: String): ExerciseTests = call("/exercises/$id/tests") { client.post(it) { authorise() } }.body()

    suspend fun reviewExercise(id: String): Exercise = call("/exercises/$id/review") { client.post(it) { authorise() } }.body()

    suspend fun finishExercise(id: String): Exercise = call("/exercises/$id/done") { client.post(it) { authorise() } }.body()

    suspend fun exerciseSolution(id: String): List<SolutionFile> = call("/exercises/$id/solution") { client.get(it) { authorise() } }.body()

    suspend fun instructions(): Instructions = call("/instructions") { client.get(it) { authorise() } }.body()

    suspend fun pullInstructions(): Instructions = call("/instructions/pull") { client.post(it) { authorise() } }.body()

    suspend fun instructionProposals(): List<InstructionProposal> = call("/instruction-proposals") { client.get(it) { authorise() } }.body()

    suspend fun approveInstructionProposal(id: String): InstructionProposal =
        call("/instruction-proposals/$id/approve") { client.post(it) { authorise() } }.body()

    suspend fun declineInstructionProposal(id: String, request: DeclineInstructionProposalRequest): InstructionProposal =
        call("/instruction-proposals/$id/decline") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun knowledgeCollections(): List<KnowledgeCollection> = call("/knowledge/collections") { client.get(it) { authorise() } }.body()

    suspend fun instructionsPage(layer: String): KnowledgePage = call("/knowledge/pages/instructions:$layer") { client.get(it) { authorise() } }.body()

    suspend fun saveInstructionsPage(layer: String, body: String, base: String): KnowledgePage =
        call("/knowledge/pages/instructions:$layer") { client.patch(it) { authorise(); json(SaveInstructionsPageRequest(body, base)) } }.body()

    suspend fun acceptInstructionsPageProposal(layer: String, id: String) {
        call("/knowledge/pages/instructions:$layer/proposals/$id/accept") { client.post(it) { authorise() } }
    }

    suspend fun declineInstructionsPageProposal(layer: String, id: String) {
        call("/knowledge/pages/instructions:$layer/proposals/$id/decline") { client.post(it) { authorise(); json(DeclineInstructionProposalRequest()) } }
    }

    suspend fun conversationConnections(): List<ConversationConnection> = call("/conversation-connections") { client.get(it) { authorise() } }.body()

    suspend fun revokeConversationConnection(id: String): ConversationConnection =
        call("/conversation-connections/$id") { client.delete(it) { authorise() } }.body()

    suspend fun groupConnections(): List<GroupConnection> = call("/group-connections") { client.get(it) { authorise() } }.body()

    suspend fun connectGroups(request: CreateGroupConnectionRequest): GroupConnection =
        call("/group-connections") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun setMessenger(id: String, request: SetMessengerRequest): GroupConnection =
        call("/group-connections/$id/messenger") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun revokeGroupConnection(id: String): GroupConnection =
        call("/group-connections/$id") { client.delete(it) { authorise() } }.body()

    suspend fun approveAndConnectMessageProposal(id: String): MessageProposal =
        call("/message-proposals/$id/connect") { client.post(it) { authorise() } }.body()

    suspend fun approveAndConnectGroups(id: String): MessageProposal =
        call("/message-proposals/$id/connect-groups") { client.post(it) { authorise() } }.body()

    suspend fun messageProposals(): List<MessageProposal> = call("/message-proposals") { client.get(it) { authorise() } }.body()

    suspend fun approveMessageProposal(id: String): MessageProposal =
        call("/message-proposals/$id/approve") { client.post(it) { authorise() } }.body()

    suspend fun declineMessageProposal(id: String): MessageProposal =
        call("/message-proposals/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun inboxFeed(): InboxFeed = call("/inbox/feed") { client.get(it) { authorise() } }.body()

    suspend fun groupIssueDraft(): GroupIssueDraft = call("/group-issue-draft") { client.get(it) { authorise() } }.body()

    suspend fun saveGroupIssueDraft(draft: GroupIssueDraft) {
        call("/group-issue-draft") { client.put(it) { authorise(); json(draft) } }
    }

    suspend fun discardGroupIssueDraft() {
        call("/group-issue-draft") { client.delete(it) { authorise() } }
    }

    suspend fun groupIssues(): List<GroupIssue> = call("/group-issues") { client.get(it) { authorise() } }.body()

    suspend fun createGroupIssue(request: CreateGroupIssueRequest): GroupIssue = call("/group-issues") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun groupIssue(id: String): GroupIssueDetail = call("/group-issues/$id") { client.get(it) { authorise() } }.body()

    suspend fun updateGroupIssue(id: String, request: UpdateGroupIssueRequest): GroupIssue = call("/group-issues/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun linkGroupIssue(id: String, relation: IssueRelation, otherId: String): GroupIssue = call("/group-issues/$id/links") { client.post(it) { authorise(); json(IssueLinkRequest(relation, otherId)) } }.body()

    suspend fun unlinkGroupIssue(id: String, relation: IssueRelation, otherId: String): GroupIssue = call("/group-issues/$id/links/${relation.wire}/$otherId") { client.delete(it) { authorise() } }.body()

    suspend fun deleteGroupIssue(id: String) {
        call("/group-issues/$id") { client.delete(it) { authorise() } }
    }

    suspend fun readGroupIssue(id: String): GroupIssue = call("/group-issues/$id/read") { client.post(it) { authorise() } }.body()

    suspend fun readGroupIssues(ids: List<String>): List<GroupIssue> = call("/group-issues/read") { client.post(it) { authorise(); json(ReadGroupIssuesRequest(ids)) } }.body()

    suspend fun issueTypes(): List<IssueType> = call("/group-issue-types") { client.get(it) { authorise() } }.body()

    suspend fun createIssueType(request: CreateIssueTypeRequest): IssueType = call("/group-issue-types") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun updateIssueType(id: String, request: UpdateIssueTypeRequest): IssueType = call("/group-issue-types/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun orderIssueTypes(groupId: String, ids: List<String>): List<IssueType> = call("/group-issue-types/order") { client.put(it) { authorise(); json(IssueTypeOrderRequest(groupId, ids)) } }.body()

    suspend fun deleteIssueType(id: String, moveTo: String?) {
        call("/group-issue-types/$id") { client.delete(it) { authorise(); moveTo?.let { target -> parameter("move_to", target) } } }
    }

    suspend fun issueViews(): List<IssueView> = call("/issue-views") { client.get(it) { authorise() } }.body()

    suspend fun createIssueView(request: CreateIssueViewRequest): IssueView = call("/issue-views") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun updateIssueView(id: String, request: UpdateIssueViewRequest): IssueView = call("/issue-views/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun deleteIssueView(id: String) {
        call("/issue-views/$id") { client.delete(it) { authorise() } }
    }

    suspend fun commentOnIssue(id: String, body: String): IssueEntry = call("/group-issues/$id/comments") { client.post(it) { authorise(); json(IssueCommentRequest(body)) } }.body()

    suspend fun editIssueComment(id: String, entryId: String, body: String): IssueEntry = call("/group-issues/$id/comments/$entryId") { client.patch(it) { authorise(); json(IssueCommentRequest(body)) } }.body()

    suspend fun deleteIssueComment(id: String, entryId: String) {
        call("/group-issues/$id/comments/$entryId") { client.delete(it) { authorise() } }
    }

    suspend fun uploadIssueFile(name: String, mediaType: String, bytes: ByteArray, onProgress: (Int) -> Unit): Attachment =
        call("/group-issues/images") {
            client.post(it) {
                authorise()
                parameter("name", name)
                contentType(ContentType.parse(mediaType))
                setBody(bytes)
                onUpload { sent, total -> if (total != null && total > 0) onProgress((sent * 100 / total).toInt()) }
            }
        }.body()

    suspend fun startProposals(): List<StartProposal> = call("/start-proposals") { client.get(it) { authorise() } }.body()

    suspend fun approveStartProposal(id: String, choices: Map<String, StartProposalChoice>): StartProposal =
        call("/start-proposals/$id/approve") { client.post(it) { authorise(); json(ApproveStartProposalRequest(choices)) } }.body()

    suspend fun approveAndConnectStartProposal(id: String, choices: Map<String, StartProposalChoice>): StartProposal =
        call("/start-proposals/$id/connect") { client.post(it) { authorise(); json(ApproveStartProposalRequest(choices)) } }.body()

    suspend fun declineStartProposal(id: String): StartProposal =
        call("/start-proposals/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun apiAccessRequests(): List<ApiAccessRequest> = call("/api-access-requests") { client.get(it) { authorise() } }.body()

    suspend fun approveApiAccessRequest(id: String, scopes: List<String>): ApiAccessRequest =
        call("/api-access-requests/$id/approve") { client.post(it) { authorise(); json(ApproveApiAccessRequest(scopes)) } }.body()

    suspend fun declineApiAccessRequest(id: String): ApiAccessRequest =
        call("/api-access-requests/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun sshAccessRequests(): List<SshAccessRequest> = call("/ssh-access-requests") { client.get(it) { authorise() } }.body()

    suspend fun approveSshAccessRequest(id: String, minutes: Int): SshAccessRequest =
        call("/ssh-access-requests/$id/approve") { client.post(it) { authorise(); json(ApproveSshAccessRequest(minutes)) } }.body()

    suspend fun declineSshAccessRequest(id: String): SshAccessRequest =
        call("/ssh-access-requests/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun revokeSshAccessRequest(id: String): SshAccessRequest =
        call("/ssh-access-requests/$id/revoke") { client.post(it) { authorise() } }.body()

    suspend fun memoryApprovals(): List<MemoryApproval> = call("/memory-approvals") { client.get(it) { authorise() } }.body()

    suspend fun approveMemoryApproval(id: String): MemoryApproval = call("/memory-approvals/$id/approve") { client.post(it) { authorise() } }.body()

    suspend fun declineMemoryApproval(id: String): MemoryApproval = call("/memory-approvals/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun setInstructionSource(request: SetInstructionSourceRequest): Instructions =
        call("/instruction-source") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun clearInstructionSource() {
        call("/instruction-source") { client.delete(it) { authorise() } }
    }

    suspend fun projects(): List<Project> = call("/projects") { client.get(it) { authorise() } }.body()

    suspend fun createProject(request: CreateProjectRequest): Project =
        call("/projects") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun checkoutProject(id: String, nodeId: String, path: String? = null, newFolder: String? = null): Project =
        call("/projects/$id/checkout") { client.post(it) { authorise(); json(CheckoutProjectRequest(nodeId, path, newFolder)) } }.body()

    suspend fun removeCheckout(id: String, nodeId: String) {
        call("/projects/$id/checkouts/$nodeId") { client.delete(it) { authorise() } }
    }

    suspend fun existingWorktrees(projectId: String, nodeId: String? = null): List<ExistingWorktree> =
        call("/projects/$projectId/worktrees") { client.get(it) { authorise(); nodeId?.let { node -> parameter("node_id", node) } } }.body()

    suspend fun artifacts(): List<Artifact> = call("/artifacts") { client.get(it) { authorise() } }.body()

    suspend fun artifactLinks(id: String): List<ArtifactLink> = call("/artifacts/$id/links") { client.get(it) { authorise() } }.body()

    suspend fun linkArtifact(id: String, request: LinkArtifactRequest): ArtifactLink =
        call("/artifacts/$id/links") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun unlinkArtifact(id: String, linkId: String) {
        call("/artifacts/$id/links/$linkId") { client.delete(it) { authorise() } }
    }

    suspend fun artifactAccessRequests(): List<ArtifactAccessRequest> = call("/artifact-access-requests") { client.get(it) { authorise() } }.body()

    suspend fun approveArtifactAccessRequest(id: String, project: Boolean): ArtifactAccessRequest =
        call("/artifact-access-requests/$id/approve") { client.post(it) { authorise(); json(ApproveArtifactAccessRequest(project)) } }.body()

    suspend fun declineArtifactAccessRequest(id: String): ArtifactAccessRequest =
        call("/artifact-access-requests/$id/decline") { client.post(it) { authorise() } }.body()

    suspend fun artifact(id: String): Artifact = call("/artifacts/$id") { client.get(it) { authorise() } }.body()

    suspend fun artifactThumbnail(id: String): ByteArray = call("/artifacts/$id/thumbnail") { client.get(it) { authorise() } }.body()

    suspend fun artifactContent(id: String, version: Int): ByteArray = call("/artifacts/$id/versions/$version/content") { client.get(it) { authorise() } }.body()

    suspend fun createArtifact(request: CreateArtifactRequest): Artifact =
        call("/artifacts") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun editArtifact(id: String, request: PatchArtifactRequest): Artifact =
        call("/artifacts/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun deleteArtifact(id: String) {
        call("/artifacts/$id") { client.delete(it) { authorise() } }
    }

    suspend fun createKnowledgeCollection(name: String): KnowledgeCollection =
        call("/knowledge/collections") { client.post(it) { authorise(); json(CreateKnowledgeCollectionRequest(name)) } }.body()

    suspend fun patchKnowledgeCollection(id: String, request: PatchKnowledgeCollectionRequest) {
        call("/knowledge/collections/$id") { client.patch(it) { authorise(); json(request) } }
    }

    suspend fun deleteKnowledgeCollection(id: String) {
        call("/knowledge/collections/$id") { client.delete(it) { authorise() } }
    }

    suspend fun knowledgePage(id: String): KnowledgePage = call("/knowledge/pages/$id") { client.get(it) { authorise() } }.body()

    suspend fun createKnowledgePage(request: CreateKnowledgePageRequest): KnowledgePage =
        call("/knowledge/pages") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun patchKnowledgePage(id: String, request: PatchKnowledgePageRequest): KnowledgePage =
        call("/knowledge/pages/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun deleteKnowledgePage(id: String) {
        call("/knowledge/pages/$id") { client.delete(it) { authorise() } }
    }

    suspend fun searchKnowledge(query: String, kind: String, collectionId: String?, limit: Int, offset: Int): KnowledgeSearchResults =
        call("/knowledge/search") {
            client.get(it) {
                authorise()
                parameter("q", query)
                parameter("kind", kind)
                collectionId?.let { id -> parameter("collection", id) }
                parameter("limit", limit)
                parameter("offset", offset)
            }
        }.body()

    suspend fun firewallRules(): FirewallRules = call("/firewall/rules") { client.get(it) { authorise() } }.body()

    suspend fun createFirewallRule(request: CreateFirewallRuleRequest): FirewallRule =
        call("/firewall/rules") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun patchFirewallRule(id: String, request: PatchFirewallRuleRequest) {
        call("/firewall/rules/$id") { client.patch(it) { authorise(); json(request) } }
    }

    suspend fun deleteFirewallRule(id: String) {
        call("/firewall/rules/$id") { client.delete(it) { authorise() } }
    }

    suspend fun firewallEvents(way: String?, action: String?, before: String?, limit: Int): FirewallEvents =
        call("/firewall/events") {
            client.get(it) {
                authorise()
                way?.let { value -> parameter("way", value) }
                action?.let { value -> parameter("action", value) }
                before?.let { value -> parameter("before", value) }
                parameter("limit", limit)
            }
        }.body()

    suspend fun allowFirewallEvent(id: String, once: Boolean): FirewallAllowance =
        call("/firewall/events/$id/allow") { client.post(it) { authorise(); json(AllowFirewallEventRequest(once)) } }.body()

    suspend fun deleteFirewallAllowance(id: String) {
        call("/firewall/allowances/$id") { client.delete(it) { authorise() } }
    }

    suspend fun schedules(): List<Schedule> = call("/schedules") { client.get(it) { authorise() } }.body()

    suspend fun createSchedule(request: CreateScheduleRequest): Schedule =
        call("/schedules") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun pauseSchedule(id: String, paused: Boolean): Schedule =
        call("/schedules/$id") { client.patch(it) { authorise(); json(PatchScheduleRequest(paused = paused)) } }.body()

    suspend fun editSchedule(id: String, request: PatchScheduleRequest): Schedule =
        call("/schedules/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun runSchedule(id: String): ScheduleRun =
        call("/schedules/$id/run") { client.post(it) { authorise() } }.body()

    suspend fun confirmSchedule(id: String, request: ConfirmScheduleRequest): Schedule =
        call("/schedules/$id/confirm") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun declineSchedule(id: String) {
        call("/schedules/$id/decline") { client.post(it) { authorise() } }
    }

    suspend fun deleteSchedule(id: String) {
        call("/schedules/$id") { client.delete(it) { authorise() } }
    }

    suspend fun mentionTriggers(): List<MentionTrigger> = call("/mention-triggers") { client.get(it) { authorise() } }.body()

    suspend fun createMentionTrigger(request: SaveMentionTriggerRequest): MentionTrigger =
        call("/mention-triggers") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun mentionPlaces(integration: String): List<MentionPlace> =
        call("/mention-triggers/places") { client.get(it) { authorise(); parameter("integration", integration) } }.body()

    suspend fun mentionPeople(integration: String, guildId: String?, query: String): List<MentionPerson> =
        call("/mention-triggers/people") { client.get(it) { authorise(); parameter("integration", integration); guildId?.let { guild -> parameter("guild", guild) }; parameter("query", query) } }.body()

    suspend fun saveMentionTrigger(id: String, request: SaveMentionTriggerRequest): MentionTrigger =
        call("/mention-triggers/$id") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun orderMentionTriggers(request: OrderMentionTriggersRequest): List<MentionTrigger> =
        call("/mention-triggers/order") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun deleteMentionTrigger(id: String) {
        call("/mention-triggers/$id") { client.delete(it) { authorise() } }
    }

    suspend fun setTimeZone(timeZone: String) {
        call("/me/time-zone") { client.put(it) { authorise(); json(SetTimeZoneRequest(timeZone)) } }
    }

    suspend fun scheduleRuns(): List<ScheduleRun> = call("/schedule-runs") { client.get(it) { authorise() } }.body()

    suspend fun issues(query: String = ""): Issues =
        call("/issues") { client.get(it) { authorise(); if (query.isNotBlank()) parameter("q", query.trim()) } }.body()

    suspend fun forgeAvatar(forgeId: String, url: String): ByteArray =
        call("/forges/$forgeId/avatar") { client.get(it) { authorise(); parameter("url", url) } }.body()

    suspend fun pullRequests(query: String = ""): PullRequests =
        call("/pulls") { client.get(it) { authorise(); if (query.isNotBlank()) parameter("q", query.trim()) } }.body()

    suspend fun pullRequest(forgeId: String, repository: String, number: Long): PullRequestDetail =
        call("/forges/$forgeId/pulls/$number") { client.get(it) { authorise(); parameter("repository", repository) } }.body()

    suspend fun pullRequestDiff(forgeId: String, repository: String, number: Long): PullRequestDiff =
        call("/forges/$forgeId/pulls/$number/diff") { client.get(it) { authorise(); parameter("repository", repository) } }.body()

    suspend fun imports(): List<ImportStatus> = call("/imports") { client.get(it) { authorise() } }.body()

    suspend fun importJobs(): List<ImportJob> = call("/imports/jobs") { client.get(it) { authorise() } }.body()

    suspend fun startImport(request: ImportRequest): ImportJob =
        call("/imports") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun artefactsApp(): ArtefactsApp = call("/artefacts-app") { client.get(it) { authorise() } }.body()

    suspend fun connectArtefacts(origin: String): OAuthStart =
        call("/artefacts-app/connect") { client.post(it) { authorise(); json(ConnectArtefactsRequest(origin)) } }.body()

    suspend fun disconnectArtefacts() {
        call("/artefacts-app") { client.delete(it) { authorise() } }
    }

    suspend fun startArtefactsMove() {
        call("/artefacts-app/move") { client.post(it) { authorise() } }
    }

    suspend fun cancelArtefactsMove() {
        call("/artefacts-app/move") { client.delete(it) { authorise() } }
    }

    suspend fun goBackToMyceliumCopies() {
        call("/artefacts-app/go-back") { client.post(it) { authorise() } }
    }

    suspend fun memoriesApp(): MemoriesApp = call("/memories-app") { client.get(it) { authorise() } }.body()

    suspend fun connectMemories(nodeId: String) {
        call("/memories-app/connect") { client.post(it) { authorise(); json(ConnectMemoriesRequest(nodeId)) } }
    }

    suspend fun disconnectMemories() {
        call("/memories-app") { client.delete(it) { authorise() } }
    }

    suspend fun startMemoriesMove() {
        call("/memories-app/move") { client.post(it) { authorise() } }
    }

    suspend fun cancelMemoriesMove() {
        call("/memories-app/move") { client.delete(it) { authorise() } }
    }

    suspend fun goBackFromMemories() {
        call("/memories-app/go-back") { client.post(it) { authorise() } }
    }

    suspend fun chooseMemoriesPlace(key: String, groupId: String?) {
        call("/memories-app/places/${key.encodeURLParameter()}") { client.put(it) { authorise(); json(ChooseMemoriesPlaceRequest(groupId)) } }
    }

    suspend fun deleteRefusedMemory(id: String) {
        call("/memories-app/refused/$id") { client.delete(it) { authorise() } }
    }

    suspend fun indexing(): Indexing = call("/indexing") { client.get(it) { authorise() } }.body()

    suspend fun search(query: String, limit: Int = 20): List<SearchHit> =
        call("/search") { client.get(it) { authorise(); parameter("q", query); parameter("limit", limit) } }.body()

    suspend fun conversations(archived: Boolean = false, requestId: String? = null): List<Conversation> =
        call("/conversations") { client.get(it) { authorise(); requestId?.let { id -> header(RequestIdHeader, id) }; parameter("archived", archived) } }.body()

    suspend fun conversationPage(cursor: String? = null, requestId: String? = null): ConversationPage = withContext(Dispatchers.Default) {
        call("/conversations") {
            client.get(it) {
                authorise()
                requestId?.let { id -> header(RequestIdHeader, id) }
                parameter("view", "sidebar")
                cursor?.let { next -> parameter("cursor", next) }
            }
        }.body<JsonElement>().let(::pageFrom)
    }

    suspend fun archivedPage(cursor: String? = null): ConversationPage = withContext(Dispatchers.Default) {
        call("/conversations") {
            client.get(it) {
                authorise()
                parameter("view", "archive")
                parameter("archived", true)
                cursor?.let { next -> parameter("cursor", next) }
            }
        }.body<JsonElement>().let(::pageFrom)
    }

    suspend fun conversationsWhere(parent: String? = null, assistant: String? = null, query: String? = null, status: String? = null, archived: Boolean = false, limit: Int? = null): List<Conversation> = withContext(Dispatchers.Default) {
        call("/conversations") {
            client.get(it) {
                authorise()
                parent?.let { id -> parameter("parent", id) }
                assistant?.let { id -> parameter("assistant", id) }
                query?.let { text -> parameter("q", text) }
                status?.let { value -> parameter("status", value) }
                parameter("archived", archived)
                limit?.let { most -> parameter("limit", most) }
            }
        }.body<JsonElement>().let { answer ->
            when (answer) {
                is JsonArray -> MyceliumJson.decodeFromJsonElement<List<Conversation>>(answer)
                else -> MyceliumJson.decodeFromJsonElement<ConversationList>(answer).conversations
            }
        }
    }

    suspend fun createConversation(request: CreateConversationRequest): Conversation =
        resent("/conversations") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun createChat(request: CreateChatRequest): Conversation =
        resent("/chats") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun importClaudeChats(export: ByteArray): ImportResult =
        call("/chats/import") { client.post(it) { authorise(); contentType(ContentType.Application.Json); setBody(export) } }.body()

    suspend fun conversation(id: String): Conversation = call("/conversations/$id") { client.get(it) { authorise() } }.body()

    suspend fun patchConversation(id: String, request: PatchConversationRequest): Conversation =
        call("/conversations/$id") { client.patch(it) { authorise(); json(request) } }.body()

    suspend fun completeActionItem(conversationId: String, itemId: String): Conversation =
        call("/conversations/$conversationId/action-items/$itemId") { client.delete(it) { authorise() } }.body()

    suspend fun runActionItem(conversationId: String, itemId: String, cols: Int, rows: Int): Conversation =
        call("/conversations/$conversationId/action-items/$itemId/run") { client.post(it) { authorise(); json(StartTerminalRequest(cols, rows)) } }.body()

    suspend fun continueConversation(id: String, request: ContinueRequest): Conversation =
        call("/conversations/$id/continue") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun retryConversation(id: String) {
        call("/conversations/$id/retry") { client.post(it) { authorise() } }
    }

    suspend fun dismissConversation(id: String) {
        call("/conversations/$id/dismiss") { client.post(it) { authorise() } }
    }

    suspend fun scheduleResume(id: String) {
        call("/conversations/$id/resume") { client.post(it) { authorise() } }
    }

    suspend fun cancelResume(id: String) {
        call("/conversations/$id/resume") { client.delete(it) { authorise() } }
    }

    suspend fun deleteConversation(id: String) {
        call("/conversations/$id") { client.delete(it) { authorise() } }
    }

    suspend fun startSideChat(id: String, kind: String, text: String?): Conversation =
        call("/conversations/$id/side") { client.post(it) { authorise(); json(StartSideChatRequest(kind, text)) } }.body()

    suspend fun workingCopy(id: String): WorkingCopy? = call("/conversations/$id/working-copy") { client.get(it) { authorise() } }.body()

    suspend fun movePlan(id: String, nodeId: String): MovePlan = call("/conversations/$id/move-plan") { client.get(it) { authorise(); parameter("node_id", nodeId) } }.body()

    suspend fun requestMove(id: String, request: MoveRequest): MoveProgress = call("/conversations/$id/move") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun currentMove(id: String): MoveProgress? = call("/conversations/$id/move") { client.get(it) { authorise() } }.body()

    suspend fun applyLeftBehind(id: String, branch: String): AppliedLeftBehind = call("/conversations/$id/left-behind/apply") { client.post(it) { authorise(); json(ApplyLeftBehindRequest(branch)) } }.body()

    suspend fun cancelMove(id: String) {
        call("/conversations/$id/move") { client.delete(it) { authorise() } }
    }

    suspend fun goal(id: String): Goal? = call("/conversations/$id/goal") { client.get(it) { authorise() } }.body()

    suspend fun setGoal(id: String, request: SetGoalRequest): Goal = call("/conversations/$id/goal") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun saveTodos(id: String, request: SaveTodosRequest) {
        call("/conversations/$id/todos") { client.put(it) { authorise(); json(request) } }
    }

    suspend fun pauseGoal(id: String, paused: Boolean): Goal = call("/conversations/$id/goal") { client.patch(it) { authorise(); json(PatchGoalRequest(paused)) } }.body()

    suspend fun sendGoalAgain(id: String): Goal = call("/conversations/$id/goal/send") { client.post(it) { authorise() } }.body()

    suspend fun nudgeGoal(id: String): Goal = call("/conversations/$id/goal/nudge") { client.post(it) { authorise() } }.body()

    suspend fun continueGoal(id: String, note: String?): Goal = call("/conversations/$id/goal/continue") { client.post(it) { authorise(); json(ContinueGoalRequest(note)) } }.body()

    suspend fun clearGoal(id: String) {
        call("/conversations/$id/goal") { client.delete(it) { authorise() } }
    }

    suspend fun walkthrough(id: String): Walkthrough? = call("/conversations/$id/walkthrough") { client.get(it) { authorise() } }.body()

    suspend fun walkthroughUncovered(id: String): List<WalkthroughFile> = call("/walkthroughs/$id/uncovered") { client.get(it) { authorise() } }.body()

    suspend fun walkthroughAnswers(id: String): List<WalkthroughAnswer> = call("/walkthroughs/$id/answers") { client.get(it) { authorise() } }.body()

    suspend fun answerWalkthroughCheck(id: String, step: Int, request: WalkthroughAnswerRequest): WalkthroughAnswer =
        call("/walkthroughs/$id/answers/$step") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun reviewWalkthroughStep(id: String, step: Int, reviewed: Boolean): Walkthrough =
        call("/walkthroughs/$id/reviewed/$step") { if (reviewed) client.put(it) { authorise() } else client.delete(it) { authorise() } }.body()

    suspend fun addWalkthroughNote(id: String, request: WalkthroughNoteRequest): WalkthroughNote = call("/walkthroughs/$id/notes") { client.post(it) { authorise(); json(request) } }.body()

    suspend fun walkthroughNotes(id: String): List<WalkthroughNote> = call("/walkthroughs/$id/notes") { client.get(it) { authorise() } }.body()

    suspend fun markWalkthroughNotesSent(id: String) {
        call("/walkthroughs/$id/notes/sent") { client.post(it) { authorise() } }
    }

    suspend fun removeWalkthroughNote(id: String, noteId: String) {
        call("/walkthroughs/$id/notes/$noteId") { client.delete(it) { authorise() } }
    }

    suspend fun dismissWalkthrough(id: String) {
        call("/walkthroughs/$id/dismissal") { client.put(it) { authorise() } }
    }

    suspend fun reopenWalkthrough(id: String) {
        call("/walkthroughs/$id/dismissal") { client.delete(it) { authorise() } }
    }

    suspend fun markOpened(id: String) {
        call("/conversations/$id/opened") { client.post(it) { authorise() } }
    }

    suspend fun files(id: String, query: String): List<String> =
        call("/conversations/$id/files") { client.get(it) { authorise(); parameter("query", query) } }.body()

    suspend fun gitStatus(id: String): GitStatus = call("/conversations/$id/git/status") { client.get(it) { authorise() } }.body()

    suspend fun gitLog(id: String, limit: Int = 50): List<GitCommit> =
        call("/conversations/$id/git/log") { client.get(it) { authorise(); parameter("limit", limit) } }.body()

    suspend fun gitGraph(id: String, skip: Int = 0, limit: Int = 200): List<GraphCommit> =
        call("/conversations/$id/git/graph") { client.get(it) { authorise(); parameter("skip", skip); parameter("limit", limit) } }.body()

    suspend fun gitShow(id: String, hash: String): GitDiff =
        call("/conversations/$id/git/show") { client.get(it) { authorise(); parameter("hash", hash) } }.body()

    suspend fun gitBranches(id: String): GitBranches = call("/conversations/$id/git/branches") { client.get(it) { authorise() } }.body()

    suspend fun gitStack(id: String): GitStack = call("/conversations/$id/git/stack") { client.get(it) { authorise() } }.body()

    suspend fun gitSwitch(id: String, branch: String, create: Boolean = false, track: String? = null) {
        call("/conversations/$id/git/switch") { client.post(it) { authorise(); json(GitSwitchRequest(branch, create, track)) } }
    }

    suspend fun gitDiff(id: String, path: String, staged: Boolean): GitDiff =
        call("/conversations/$id/git/diff") { client.get(it) { authorise(); parameter("path", path); parameter("staged", staged) } }.body()

    suspend fun gitChangesLayout(id: String): ChangesLayout =
        call("/conversations/$id/git/changes-layout") { client.get(it) { authorise() } }.body()

    suspend fun gitChangesRows(id: String, ranges: List<RowRange>): ChangesRows =
        call("/conversations/$id/git/changes-rows") { client.post(it) { authorise(); json(RowsRequest(ranges)) } }.body()

    suspend fun gitStage(id: String, paths: List<String>) {
        call("/conversations/$id/git/stage") { client.post(it) { authorise(); json(GitPathsRequest(paths)) } }
    }

    suspend fun gitUnstage(id: String, paths: List<String>) {
        call("/conversations/$id/git/unstage") { client.post(it) { authorise(); json(GitPathsRequest(paths)) } }
    }

    suspend fun gitHunk(id: String, path: String, row: Int, fingerprint: String, action: String) {
        call("/conversations/$id/git/hunk") { client.post(it) { authorise(); json(GitHunkRequest(path, row, fingerprint, action)) } }
    }

    suspend fun gitFile(id: String, path: String, content: String? = null, expected: String? = null): GitFileContent =
        call("/conversations/$id/git/file") { client.post(it) { authorise(); json(GitFileRequest(path, content, expected)) } }.body()

    suspend fun gitStageAll(id: String) {
        call("/conversations/$id/git/stage-all") { client.post(it) { authorise() } }
    }

    suspend fun gitCommit(id: String, message: String, amend: Boolean = false, signoff: Boolean = false, noVerify: Boolean = false) {
        call("/conversations/$id/git/commit") { client.post(it) { authorise(); json(GitCommitRequest(message, amend, signoff, noVerify)) } }
    }

    suspend fun gitFetch(id: String) {
        call("/conversations/$id/git/fetch") { client.post(it) { authorise() } }
    }

    suspend fun gitPull(id: String, rebase: Boolean = false) {
        call("/conversations/$id/git/pull") { client.post(it) { authorise(); json(GitPullRequest(rebase)) } }
    }

    suspend fun gitPush(id: String, force: Boolean = false) {
        call("/conversations/$id/git/push") { client.post(it) { authorise(); json(GitPushRequest(force)) } }
    }

    suspend fun gitUndo(id: String): GitUndone = call("/conversations/$id/git/undo") { client.post(it) { authorise() } }.body()

    suspend fun gitTownSync(id: String) {
        call("/conversations/$id/git/town/sync") { client.post(it) { authorise() } }
    }

    suspend fun gitTownPropose(id: String) {
        call("/conversations/$id/git/town/propose") { client.post(it) { authorise() } }
    }

    suspend fun sessionUpdates(id: String): List<JsonObject> = call("/conversations/$id/session") { client.get(it) { authorise() } }.body()

    suspend fun events(id: String, after: Long = 0, limit: Int = 500, before: Long? = null, requestId: String? = null): List<Event> =
        call("/conversations/$id/events") {
            client.get(it) {
                authorise()
                requestId?.let { id -> header(RequestIdHeader, id) }

                if (before == null) {
                    parameter("after", after)
                } else {
                    parameter("before", before)
                }

                parameter("limit", limit)
            }
        }.body()

    suspend fun find(id: String, query: String, before: Long? = null): FoundMessages =
        call("/conversations/$id/find") { client.get(it) { authorise(); parameter("q", query); before?.let { seq -> parameter("before", seq) } } }.body()

    suspend fun sendPrompt(id: String, text: String, attachments: List<Attachment> = emptyList(), clientId: String? = null): String? {
        val response = resent("/conversations/$id/prompt") { client.post(it) { authorise(); json(PromptRequest(text, attachments, clientId = clientId)) } }

        if (response.status != HttpStatusCode.Accepted) {
            return null
        }

        return response.body<PromptAccepted>().message
    }

    suspend fun uploadAttachment(id: String, name: String, mediaType: String, bytes: ByteArray): Attachment =
        call("/conversations/$id/attachments") {
            client.post(it) {
                authorise()
                parameter("name", name)
                contentType(ContentType.parse(mediaType))
                setBody(bytes)
            }
        }.body()

    suspend fun transcribe(audio: ByteArray): String =
        call("/transcriptions") {
            client.post(it) {
                authorise()
                contentType(ContentType("audio", "wav"))
                setBody(audio)
            }
        }.body<Transcription>().text

    suspend fun privacy(): PrivacySettings = call("/privacy") { client.get(it) { authorise() } }.body()

    suspend fun chooseSpeechModel(purpose: String, request: ChooseSpeechModelRequest): PrivacySettings = call("/speech/choices/$purpose") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun chooseLocalSpeechModel(request: ChooseLocalSpeechModelRequest): PrivacySettings = call("/speech/local") { client.put(it) { authorise(); json(request) } }.body()

    suspend fun removeLocalSpeechModel(): PrivacySettings = call("/speech/local") { client.delete(it) { authorise() } }.body()

    suspend fun attachmentBytes(sha256: String): ByteArray =
        call("/attachments/$sha256") { client.get(it) { authorise() } }.body()

    suspend fun remoteImage(id: String, url: String): RemoteImageResult =
        remoteImageResult(reaching { client.get("$root/api/v1/conversations/$id/remote-images") { authorise(); parameter("url", url) } })

    suspend fun artifactImage(url: String): RemoteImageResult =
        remoteImageResult(reaching { client.get("$root/api/v1/artifact-images") { authorise(); parameter("url", url) } })

    suspend fun loadRemoteImage(id: String, url: String): RemoteImageResult =
        remoteImageResult(reaching { client.post("$root/api/v1/conversations/$id/remote-images") { authorise(); json(RemoteImageRequest(url)) } })

    private suspend fun remoteImageResult(response: HttpResponse): RemoteImageResult {
        if (response.status.isSuccess()) {
            return RemoteImageResult.Bytes(response.body())
        }

        val refusal = runCatching { response.body<RemoteImageError>() }.getOrNull()

        return when {
            refusal?.error == "image_needs_click" -> RemoteImageResult.NeedsClick(refusal.host.orEmpty())
            refusal != null && response.status.value == 422 -> RemoteImageResult.Refused(refusal.message, refusal.error == "image_private_address")
            else -> response.ensureSuccess().let { RemoteImageResult.Bytes(it.body()) }
        }
    }

    suspend fun queue(id: String): List<QueuedPrompt> = call("/conversations/$id/queue") { client.get(it) { authorise() } }.body()

    suspend fun watches(id: String): List<Watch> = call("/conversations/$id/watches") { client.get(it) { authorise() } }.body()

    suspend fun deleteWatch(id: String) {
        call("/watches/$id") { client.delete(it) { authorise() } }
    }

    suspend fun editQueued(id: String, queueId: String, request: PatchQueueRequest) {
        call("/conversations/$id/queue/$queueId") { client.patch(it) { authorise(); json(request) } }
    }

    suspend fun moveQueued(id: String, queueId: String, index: Int) {
        call("/conversations/$id/queue/$queueId/move") { client.post(it) { authorise(); json(MoveQueuedRequest(index)) } }
    }

    suspend fun removeQueued(id: String, queueId: String) {
        call("/conversations/$id/queue/$queueId") { client.delete(it) { authorise() } }
    }

    suspend fun sendQueuedNow(id: String, queueId: String) {
        call("/conversations/$id/queue/$queueId/send-now") { client.post(it) { authorise() } }
    }

    suspend fun sendAllQueuedNow(id: String) {
        call("/conversations/$id/queue/send-all-now") { client.post(it) { authorise() } }
    }

    suspend fun cancel(id: String) {
        call("/conversations/$id/cancel") { client.post(it) { authorise() } }
    }

    suspend fun closeSession(id: String) {
        call("/conversations/$id/close") { client.post(it) { authorise() } }
    }

    suspend fun answerPermission(id: String, requestId: String, optionId: String) {
        call("/conversations/$id/permission") {
            client.post(it) { authorise(); json(PermissionAnswer(requestId, optionId)) }
        }
    }

    suspend fun revokePermission(id: String, tool: String) {
        call("/conversations/$id/permission/revoke") {
            client.post(it) { authorise(); json(RevokePermission(tool)) }
        }
    }

    suspend fun response(id: String, requestId: String): ResponseToEdit? =
        try {
            call("/conversations/$id/responses/$requestId") { client.get(it) { authorise() } }.body<ResponseToEdit>()
        } catch (gone: ApiException) {
            if (gone.status == 404) null else throw gone
        }

    suspend fun filterResponse(id: String, requestId: String, filter: String): ResponseFilterResult =
        call("/conversations/$id/responses/$requestId/filter") { client.post(it) { authorise(); json(ResponseFilterRequest(filter)) } }.body()

    suspend fun sendResponse(id: String, requestId: String, send: JsonElement) {
        call("/conversations/$id/responses/$requestId") { client.post(it) { authorise(); json(SendResponseRequest(send)) } }
    }

    suspend fun setConfig(id: String, request: ConfigRequest) {
        call("/conversations/$id/config") { client.post(it) { authorise(); json(request) } }
    }

    fun stream(onOpen: suspend () -> Unit = {}): Flow<StreamMessage> = channelFlow {
        val socketUrl = root.replaceFirst("http", "ws") + "/api/v1/stream"

        client.webSocket(socketUrl, request = { authorise() }) {
            onOpen()

            for (frame in incoming) {
                if (frame is Frame.Text) {
                    val message = runCatching { parseStreamMessage(frame.readText()) }.getOrNull()

                    if (message != null) {
                        send(message)
                    }
                }
            }

            val reason = withTimeoutOrNull(CloseReasonWaitMillis) { closeReason.await() }

            throw StreamClosed(reason?.code?.toInt(), reason?.message.orEmpty())
        }
    }

    suspend fun reportClientEvents(report: ClientEventReport) {
        call("/client-events") { client.post(it) { authorise(); json(report) } }
    }

    fun close() {
        client.close()
    }
}

private fun pageFrom(answer: JsonElement): ConversationPage = when (answer) {
    is JsonArray -> ConversationPage(MyceliumJson.decodeFromJsonElement<List<Conversation>>(answer))
    else -> MyceliumJson.decodeFromJsonElement<ConversationPage>(answer)
}
