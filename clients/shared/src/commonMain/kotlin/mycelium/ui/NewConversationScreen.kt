package mycelium.ui

import mycelium.state.accountShortName
import mycelium.state.favouriteOptions
import mycelium.state.reportedEffort
import mycelium.state.reportedModes
import kotlinx.serialization.json.JsonPrimitive
import mycelium.state.modelOptions
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import mycelium.api.AnyNodeId
import mycelium.api.AnyNodePick
import mycelium.api.AgentSettings
import mycelium.api.Conversation
import mycelium.api.ExistingWorktree
import mycelium.api.CreateProjectRequest
import mycelium.api.Forge
import mycelium.api.NodeSummary
import mycelium.api.Project
import mycelium.api.CreateConversationRequest
import mycelium.api.newClientId
import mycelium.api.LoginState
import mycelium.state.AppState
import mycelium.state.Choice
import mycelium.state.Store
import mycelium.state.SignInPrefix
import mycelium.state.RoutingPrefix
import mycelium.state.accountChoiceId
import mycelium.state.anyAccountId
import mycelium.api.Routing
import mycelium.state.PickerAccount
import mycelium.state.UsageUnknown
import mycelium.state.loginUsage
import mycelium.state.signInAccounts
import mycelium.state.DefaultAccountId
import mycelium.state.accountsOn
import mycelium.state.agentName
import mycelium.state.inGroup
import mycelium.state.switchableAccounts
import mycelium.state.checkedOutBranch
import mycelium.state.worktreeHint
import mycelium.state.existingWorktreeFolder
import mycelium.state.existingWorktreeName
import mycelium.state.isLaptop
import mycelium.state.randomFolderName

private const val AgentAccountSeparator = "|"

private const val RecentProjects = 3
private const val NewProjectForgePreference = "new-project-forge"

internal val PlaceMenuWidth = 360.dp

internal const val StartScreenAnchor = 0.2f

fun startableNodes(state: AppState) = state.nodes.values.filter { it.online && !it.draining }.sortedBy { it.name }

@Composable
fun NewConversationScreen(store: Store, state: AppState, onCreated: (Conversation) -> Unit, projectId: String? = null, onOpenNodes: () -> Unit = {}) {
    val platform = LocalPlatform.current
    val colors = MyTheme.colors
    val nodes = startableNodes(state)
    var nodeId by remember { mutableStateOf<String?>(null) }
    val settings = rememberAgentSettings(store)
    var pickedKey by remember { mutableStateOf<String?>(null) }
    var anyModelPicked by remember { mutableStateOf<Boolean?>(null) }
    val anyModel = anyModelPicked ?: (pickedKey == null && settings.defaultModel?.anyModel == true)
    var anyNode by remember { mutableStateOf(false) }
    var setup by remember { mutableStateOf<ProjectSetup?>(null) }
    var setupJob by remember { mutableStateOf<Job?>(null) }
    var checkedOut by remember { mutableStateOf<Project?>(null) }
    var sendAfterSetup by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    var anyNodePick by remember { mutableStateOf<AnyNodePick?>(null) }
    var cwd by remember { mutableStateOf("") }
    var prompt by remember { mutableStateOf(TextFieldValue("")) }
    val attached = rememberAttachmentDrafts()
    var cwdError by remember { mutableStateOf<String?>(null) }
    var creating by remember { mutableStateOf(false) }
    val clientId = remember { newClientId() }
    var chosenProject by remember { mutableStateOf(projectId) }
    var withoutProject by remember { mutableStateOf(false) }
    var newProjectChosen by remember { mutableStateOf(false) }
    var draft by remember { mutableStateOf(NewProjectDraft(randomFolderName(), forgeId = platform?.loadPreference(NewProjectForgePreference))) }
    var forges by remember { mutableStateOf<List<Forge>>(emptyList()) }
    var projectMenuOpen by remember { mutableStateOf(false) }
    var runOnMenuOpen by remember { mutableStateOf(false) }
    var workInMenuOpen by remember { mutableStateOf(false) }
    var settingUpProject by remember { mutableStateOf(false) }
    var browsing by remember { mutableStateOf(false) }
    var worktree by remember { mutableStateOf(false) }
    var branch by remember { mutableStateOf("") }
    var inExistingWorktree by remember { mutableStateOf(false) }
    var existingWorktrees by remember { mutableStateOf<List<ExistingWorktree>?>(null) }
    var existingWorktreesError by remember { mutableStateOf<String?>(null) }
    var chosenWorktree by remember { mutableStateOf<ExistingWorktree?>(null) }
    var branchError by remember { mutableStateOf<String?>(null) }
    var pinnedAccount by remember { mutableStateOf<String?>(null) }
    var signIn by remember { mutableStateOf<LoginSession?>(null) }
    var pickedMode by remember { mutableStateOf<String?>(null) }
    var agentSettings by remember { mutableStateOf<AgentSettings?>(null) }

    LaunchedEffect(Unit) {
        store.load { store.refreshProjects() }
    }

    LaunchedEffect(Unit) {
        agentSettings = store.agentSettings()
    }

    LaunchedEffect(draft.forgeId) {
        draft.forgeId?.let { platform?.savePreference(NewProjectForgePreference, it) }
    }

    LaunchedEffect(Unit) {
        forges = runCatching { store.api.forges() }.getOrDefault(emptyList())
    }

    val groupFilter = LocalGroupFilter.current
    val projects = state.projects.values.filter { inGroup(it.groupId, groupFilter) && it.archivedAt == null }.sortedBy { it.name }
    val newestConversations = state.conversations.values.sortedByDescending { it.updatedAt }
    val chosenCheckout = if (withoutProject || newProjectChosen) null else resolveProject(state, chosenProject, checkedOut)
    val keptNodeId = if (anyNode) null else nodeId
    val recent = newestConversations.mapNotNull { conversation -> state.projects[conversation.projectId] }.distinct().take(RecentProjects)
    val project = if (withoutProject || newProjectChosen) null else chosenCheckout ?: recent.firstOrNull()
    val projectNode = project?.let { held -> runOnNode(held, nodes, newestConversations, keptNodeId) }

    LaunchedEffect(inExistingWorktree, project?.id, projectNode?.id) {
        if (inExistingWorktree && project != null) {
            existingWorktrees = null
            existingWorktreesError = attempt { existingWorktrees = store.api.existingWorktrees(project.id, projectNode?.id) }
        }
    }

    LaunchedEffect(project?.id) {
        inExistingWorktree = false
        chosenWorktree = null
    }

    LaunchedEffect(anyNode) {
        if (anyNode) {
            inExistingWorktree = false
            chosenWorktree = null
        }
    }

    val choosingNode = project != null && !anyNode && setup == null && nodes.isNotEmpty() && projectNode == null
    val creatingProject = !withoutProject && project == null && (newProjectChosen || cwd.isBlank())
    val newProjectName = draft.name.trim()
    LaunchedEffect(runOnMenuOpen, workInMenuOpen, anyNode, state.nodes, project?.id) {
        if ((runOnMenuOpen || workInMenuOpen || anyNode) && nodes.isNotEmpty()) {
            anyNodePick = null
            anyNodePick = runCatching { store.api.anyNodePick(project?.id) }.getOrNull()
        }
    }

    val previewedNode = anyNodePick?.let { state.nodes[it.nodeId] }
    val node = when {
        setup != null -> setup?.node
        project != null && anyNode -> previewedNode ?: projectNode ?: nodes.firstOrNull()
        project != null -> projectNode ?: nodes.firstOrNull()
        anyNode -> previewedNode ?: nodes.firstOrNull()
        else -> nodes.firstOrNull { it.id == nodeId } ?: nodes.firstOrNull()
    }
    val lastNode = if (project != null) state.nodes[project.nodeId] else state.nodes.values.minByOrNull { it.name }
    val agents = node?.agents?.filter { it.available }.orEmpty()
    val favourites = rememberFavouriteModels(store)
    val options = remember(state.nodes, node) { modelOptions(state.nodes.values, node, emptyList()) }
    val favouriteOptions = favourites.list.favouriteOptions(options, emptyList()).filter { it.available }
    val explicitOption = if (anyModel) null else (options + favouriteOptions).firstOrNull { it.key == pickedKey && it.available } ?: options.firstOrNull { it.available && settings.defaultModel?.let(it::isChosen) == true } ?: favouriteOptions.firstOrNull()
    val chosenOption = if (anyModel) null else explicitOption ?: options.firstOrNull { it.available && it.agent in agents.map { held -> held.agent } }
    val chosenAgent = if (anyModel) agents.firstOrNull()?.agent else chosenOption?.agent?.takeIf { picked -> agents.any { it.agent == picked } } ?: agents.firstOrNull()?.agent
    val accounts = switchableAccounts(node, chosenAgent.orEmpty())
    val named = accounts.any { it.state == LoginState.SignedIn && it.account != null }
    val routing = when {
        anyModel -> Routing.AnyModel
        pinnedAccount == null && named -> anyAccountId(chosenAgent.orEmpty()).removePrefix(RoutingPrefix)
        else -> null
    }
    val chosenAccount = if (routing != null) null else accounts.firstOrNull { accountChoiceId(it) == pinnedAccount } ?: accounts.firstOrNull { it.state == LoginState.SignedIn }
    val pinned = if (anyModel) null else accounts.firstOrNull { accountChoiceId(it) == pinnedAccount }

    val accountRows = node?.let { held ->
        agents.flatMap { info ->
            val signedIn = accountsOn(held, info.agent).filter { it.state == LoginState.SignedIn }
            val owned = signedIn.map { PickerAccount("${info.agent}$AgentAccountSeparator${accountChoiceId(it)}", info.agent, it.account, held, true, loginUsage(it)) }

            owned.ifEmpty { listOf(PickerAccount("${info.agent}$AgentAccountSeparator$DefaultAccountId", info.agent, null, held, true, UsageUnknown)) } +
                signInAccounts(state.nodes.values, held, info.agent).map { it.copy(id = "${info.agent}$AgentAccountSeparator${it.id}") }
        }
    }.orEmpty()

    val chosenModel = explicitOption?.model.orEmpty()
    val effort = if (anyNode || routing != null) null else reportedEffort(node, chosenAgent, chosenAccount?.account, chosenModel)
    var pickedEffort by remember(node?.id, chosenAgent, chosenAccount?.account, chosenModel, effort) { mutableStateOf<String?>(null) }
    val modes = reportedModes(listOfNotNull(node).ifEmpty { state.nodes.values }, chosenAgent.orEmpty(), chosenAccount?.account)
    val defaultMode = agentSettings?.let { defaultModeOf(it, chosenAgent.orEmpty()) }
    val chosenMode = listOfNotNull(pickedMode, defaultMode).firstOrNull { held -> modes.any { it.id == held } } ?: modes.firstOrNull()?.id

    fun startSetup(target: Project, onNode: NodeSummary) {
        setupJob?.cancel()
        sendAfterSetup = false
        setup = ProjectSetup.Running(target, onNode)
        setupJob = scope.launch {
            val failure = attempt {
                val checkout = store.addCheckout(target.id, onNode.id)

                store.refreshProjects()
                checkedOut = checkout
                chosenProject = checkout.id
                withoutProject = false
                nodeId = onNode.id
                setup = null
            }

            if (failure != null) {
                setup = ProjectSetup.Failed(target, onNode, failure)
            }
        }
    }

    fun chooseProject(id: String?) {
        projectMenuOpen = false
        setupJob?.cancel()
        sendAfterSetup = false
        setup = null
        withoutProject = id == null
        newProjectChosen = false
        chosenProject = id
        worktree = false
        cwdError = null
        branchError = null
    }

    fun create() {
        if (setup is ProjectSetup.Running) {
            sendAfterSetup = true
            return
        }

        if (creating || nodes.isEmpty() || node == null || chosenAgent == null || setup is ProjectSetup.Failed) {
            return
        }

        if (choosingNode) {
            cwdError = "Choose a node to run on."
            return
        }

        if (creatingProject && newProjectName.isEmpty()) {
            cwdError = "Enter a name for the new project."
            return
        }

        if (project == null && !creatingProject && cwd.isBlank()) {
            cwdError = "Enter the folder the agent should work in, for example /home/you/project."
            return
        }

        if (project != null && worktree && branch.isBlank()) {
            branchError = "Enter a name for the new branch."
            return
        }

        if (project != null && inExistingWorktree && chosenWorktree == null) {
            branchError = "Choose a worktree to work in."
            return
        }

        cwdError = null
        branchError = null
        val files = attached.drafts.map { it.file }
        val text = prompt.text.trim()

        creating = true

        store.act {
            try {
                val forge = draft.forge(forges)
                val owner = forge?.let { draft.ownerOn(it) }
                val newProject = if (!creatingProject) null else if (draft.repository && forge != null) {
                    store.createProject(CreateProjectRequest(node.id, forge.id, "$owner/$newProjectName", newRepository = true, newFolder = newProjectName))
                } else {
                    store.createProject(CreateProjectRequest(node.id, newFolder = newProjectName))
                }
                val target = newProject ?: project
                val created = store.api.createConversation(
                    CreateConversationRequest(
                        if (anyNode && newProject == null) AnyNodeId else node.id,
                        chosenAgent,
                        account = chosenAccount?.account,
                        routing = routing,
                        cwd = if (target == null) cwd.trim() else null,
                        projectId = target?.id,
                        branch = if (project != null && worktree) branch.trim() else null,
                        worktreePath = chosenWorktree?.path?.takeIf { project != null && inExistingWorktree },
                        prompt = text.ifEmpty { null }.takeIf { files.isEmpty() },
                        model = chosenModel.ifEmpty { null },
                        mode = pickedMode?.takeIf { it == chosenMode },
                        config = effort?.let { setting -> pickedEffort?.let { mapOf(setting.id to JsonPrimitive(it)) } },
                        clientId = clientId,
                    ),
                )

                if (files.isNotEmpty()) {
                    store.send(created.id, text, files)
                }

                onCreated(created)
            } finally {
                creating = false
            }
        }
    }

    LaunchedEffect(setup, sendAfterSetup) {
        if (setup == null && sendAfterSetup) {
            sendAfterSetup = false
            create()
        }
    }

    Column(Modifier.fillMaxSize()) {
        Bar {
            if (LocalOpenList.current != null) {
                OpenListButton()
            }

            BarTitle("New conversation")
        }

        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier.widthIn(max = readingMeasure()).fillMaxWidth().padding(top = maxHeight * StartScreenAnchor).padding(Tokens.Space.S4),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(Tokens.Space.S6),
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Tokens.Space.S1)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Label("What should we build in ", style = Tokens.Type.Display)

                        Box {
                            Row(
                                Modifier.pressable({ projectMenuOpen = true }, description = if (creatingProject) "Project: $newProjectName, new" else "Project: ${project?.name ?: "No project"}", shape = ControlShape),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Label(if (creatingProject) newProjectName else project?.name ?: "No project", style = Tokens.Type.Display, decoration = LabelDecoration.DottedUnderline)
                                Icon(MyIcon.ChevronDown, colors.textMuted)
                            }

                            if (projectMenuOpen) {
                                ProjectMenu(
                                    projects,
                                    state.nodes,
                                    project?.id,
                                    "Project",
                                    onDismiss = { projectMenuOpen = false },
                                    recent = recent,
                                    showNodes = false,
                                    noProjectLabel = "No project, choose a folder",
                                    onNewProject = { projectMenuOpen = false; settingUpProject = true },
                                    newProject = NewProjectOption(
                                        draft,
                                        creatingProject,
                                        node?.name,
                                        forges,
                                        onChoose = {
                                            setupJob?.cancel()
                                            sendAfterSetup = false
                                            setup = null
                                            withoutProject = false
                                            newProjectChosen = true
                                            chosenProject = null
                                            worktree = false
                                            cwdError = null
                                            branchError = null
                                        },
                                        onChange = { draft = it },
                                        onSubmit = { projectMenuOpen = false; create() },
                                    ),
                                    onSelect = ::chooseProject,
                                )
                            }
                        }

                        Label("?", style = Tokens.Type.Display)
                    }

                    val withoutProjectOffered = project != null || creatingProject

                    MyButton({ if (withoutProjectOffered) chooseProject(null) }, Modifier.keptHidden(!withoutProjectOffered), text = "or start without a project", size = ButtonSize.Sm, muted = true)
                }

                Column(verticalArrangement = Arrangement.spacedBy(Tokens.Space.S3)) {
                    ComposerCard(
                        value = prompt,
                        onValueChange = { prompt = it },
                        placeholder = "Ask, plan or build",
                        onSubmit = ::create,
                        attachments = attached.controls(),
                        subject = BarSubject.NewConversation,
                        error = cwdError ?: branchError,
                        setup = setup?.let { current ->
                            {
                                SetupStrip(
                                    current,
                                    SetupActions(
                                        onCancel = { setupJob?.cancel(); sendAfterSetup = false; setup = null },
                                        onRetry = { startSetup(current.project, current.node) },
                                        onStartOnAnyNode = { setupJob?.cancel(); sendAfterSetup = false; setup = null; anyNode = true },
                                    ),
                                )
                            }
                        },
                        strip = if (nodes.isEmpty()) lastNode?.let { last ->
                            {
                                MyButton(
                                    onOpenNodes,
                                    text = "${last.name} · Offline",
                                    icon = MyIcon.Alert,
                                    description = "Place: ${last.name} is offline",
                                    muted = true,
                                    trailingIcon = MyIcon.ChevronDown,
                                )
                            }
                        } else node?.let { placed ->
                            {
                                val from = project?.checkoutOn(placed.id)?.let { checkedOutBranch(it, state.conversations.values) }
                                val where = when {
                                    creatingProject -> "New folder"
                                    project == null && cwd.isBlank() -> "Choose a folder"
                                    project == null -> cwd.trim().trimEnd('/').substringAfterLast('/').ifEmpty { cwd.trim() }
                                    worktree -> from?.let { "From $it" } ?: "New worktree"
                                    inExistingWorktree -> chosenWorktree?.let(::existingWorktreeName) ?: "Choose a worktree"
                                    else -> "Checkout"
                                }
                                val description = when {
                                    creatingProject -> "Folder: new folder ~/projects/$newProjectName"
                                    project == null && cwd.isBlank() -> "Folder: choose a folder"
                                    project == null -> "Folder: ${cwd.trim()}"
                                    worktree -> "Work in a new worktree${from?.let { ", from $it" }.orEmpty()}"
                                    inExistingWorktree -> chosenWorktree?.let { "Work in the worktree ${existingWorktreeName(it)}" } ?: "Work in an existing worktree, choose one"
                                    else -> "Work in the existing checkout"
                                }

                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                    Box {
                                        MyButton(
                                            { runOnMenuOpen = true },
                                            text = if (anyNode) "Any node" else if (choosingNode) "Choose a node" else placed.name,
                                            icon = if (anyNode || choosingNode) MyIcon.Server else nodeIcon(placed),
                                            iconColour = if (anyNode || choosingNode) null else nodeColour(placed),
                                            description = "Run on ${if (anyNode) "any node" else if (choosingNode) "nothing, choose a node" else placed.name}",
                                            muted = true,
                                            size = ButtonSize.Sm,
                                            selected = runOnMenuOpen,
                                            trailingIcon = MyIcon.ChevronDown,
                                        )

                                        if (runOnMenuOpen) {
                                            MenuPopup(onDismiss = { runOnMenuOpen = false }, width = PlaceMenuWidth) {
                                                MenuLabel("Run on")

                                                MenuItem(
                                                    "Any node",
                                                    onClick = { setupJob?.cancel(); sendAfterSetup = false; setup = null; anyNode = true; runOnMenuOpen = false },
                                                    checked = anyNode,
                                                    hint = anyNodePick?.let { "${it.name} now, most free" },
                                                    leading = MyIcon.Server,
                                                )

                                                Hairline(Modifier.padding(vertical = Tokens.Space.S1))

                                                val checkoutNodes = project?.let { held -> nodes.filter { held.checkoutOn(it.id) != null } }.orEmpty()
                                                val otherNodes = nodes.filter { it !in checkoutNodes }
                                                val lastUsed = project?.let { lastUsedNode(it, nodes, newestConversations) }

                                                fun leaveSetup() {
                                                    setupJob?.cancel()
                                                    sendAfterSetup = false
                                                    setup = null
                                                    runOnMenuOpen = false
                                                    anyNode = false
                                                    cwdError = null
                                                }

                                                if (project != null && checkoutNodes.isNotEmpty()) {
                                                    MenuLabel("Checkouts of ${project.name}")

                                                    for (option in checkoutNodes) {
                                                        MenuItem(
                                                            option.name,
                                                            onClick = {
                                                                leaveSetup()
                                                                chosenProject = project.id
                                                                withoutProject = false
                                                                nodeId = option.id
                                                            },
                                                            checked = !anyNode && !choosingNode && option.id == placed.id,
                                                            hint = if (option.id == lastUsed?.id) "Last used" else project.checkoutOn(option.id)?.let { checkedOutBranch(it, state.conversations.values) },
                                                            leading = nodeIcon(option),
                                                            leadingColour = nodeColour(option),
                                                        )
                                                    }

                                                    if (otherNodes.isNotEmpty()) {
                                                        Hairline(Modifier.padding(vertical = Tokens.Space.S1))
                                                    }
                                                }

                                                for (option in otherNodes) {
                                                    val cloning = project != null && cloneable(project)

                                                    MenuItem(
                                                        if (cloning) "Clone onto ${option.name}" else option.name,
                                                        onClick = {
                                                            leaveSetup()

                                                            when {
                                                                project == null -> Unit
                                                                cloning -> startSetup(project, option)
                                                                else -> {
                                                                    withoutProject = true
                                                                    worktree = false
                                                                }
                                                            }

                                                            nodeId = option.id
                                                        },
                                                        checked = project == null && !anyNode && option.id == placed.id,
                                                        hint = if (project != null && !cloning) "No checkout, choose a folder" else null,
                                                        leading = nodeIcon(option),
                                                        leadingColour = nodeColour(option),
                                                    )
                                                }

                                                Hairline(Modifier.padding(vertical = Tokens.Space.S1))

                                                MenuItem("Load balancing", onClick = { runOnMenuOpen = false; store.openScreen("settings/agents") }, leading = MyIcon.Settings)
                                            }
                                        }
                                    }

                                    Box {
                                        MyButton(
                                            { workInMenuOpen = true },
                                            text = where,
                                            icon = when {
                                                creatingProject -> MyIcon.FolderPlus
                                                project != null && (worktree || inExistingWorktree) -> MyIcon.Branch
                                                else -> MyIcon.Folder
                                            },
                                            description = description,
                                            muted = true,
                                            size = ButtonSize.Sm,
                                            selected = workInMenuOpen,
                                            trailingIcon = MyIcon.ChevronDown,
                                        )

                                        if (workInMenuOpen) {
                                            MenuPopup(onDismiss = { workInMenuOpen = false }, width = PlaceMenuWidth) {
                                                if (project != null) {
                                                    MenuLabel("Work in")
                                                    MenuItem("Existing checkout", onClick = { worktree = false; inExistingWorktree = false; branchError = null }, checked = !worktree && !inExistingWorktree, leading = MyIcon.Folder)
                                                    MenuItem("Existing worktree", onClick = { worktree = false; inExistingWorktree = true; anyNode = false; branchError = null }, checked = inExistingWorktree, leading = MyIcon.Branch)

                                                    if (inExistingWorktree) {
                                                        Column(Modifier.padding(start = Tokens.Space.S6)) {
                                                            val listed = existingWorktrees

                                                            when {
                                                                existingWorktreesError != null -> Label(existingWorktreesError.orEmpty(), Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1), Tokens.Type.Meta, colors.statusFailed)
                                                                listed == null -> MenuLabel("Finding worktrees")
                                                                listed.isEmpty() -> MenuLabel("No other worktrees of ${project.name} on ${placed.name}")
                                                                else -> for (option in listed) {
                                                                    MenuItem(existingWorktreeName(option), onClick = { chosenWorktree = option; branchError = null; workInMenuOpen = false }, checked = option.path == chosenWorktree?.path, hint = existingWorktreeFolder(option), checkSlot = true)
                                                                }
                                                            }
                                                        }
                                                    }

                                                    MenuItem("New worktree", onClick = { worktree = true; inExistingWorktree = false; branchError = null }, checked = worktree, leading = MyIcon.Branch)

                                                    if (worktree) {
                                                        TextInput(
                                                            branch,
                                                            { branch = it },
                                                            label = "New branch",
                                                            modifier = Modifier.padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
                                                            placeholder = "feature/restore-copy",
                                                            mono = true,
                                                            onSubmit = { workInMenuOpen = false; create() },
                                                            hint = worktreeHint(project, branch, state.conversations.values),
                                                        )
                                                    }
                                                } else if (!newProjectChosen) {
                                                    Row(
                                                        Modifier.fillMaxWidth().padding(horizontal = Tokens.Space.S2, vertical = Tokens.Space.S1),
                                                        horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                                                        verticalAlignment = Alignment.Bottom,
                                                    ) {
                                                        TextInput(cwd, { cwd = it }, label = "Folder", modifier = Modifier.weight(1f), placeholder = "/home/you/project", mono = true, onSubmit = { workInMenuOpen = false; create() })
                                                        MyButton({ workInMenuOpen = false; browsing = true }, text = "Browse", icon = MyIcon.Folder, description = "Browse folders on ${placed.name}", variant = ButtonVariant.Outline)
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        },
                        notice = if (nodes.isEmpty()) ({
                            val shape = RoundedCornerShape(Tokens.Radius.Block)

                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .padding(bottom = Tokens.Space.S2)
                                    .background(colors.bgContent, shape)
                                    .border(Tokens.Size.Hairline, colors.border, shape)
                                    .padding(start = Tokens.Space.S2, top = Tokens.Space.S1_5, end = Tokens.Space.S1_5, bottom = Tokens.Space.S1_5),
                                horizontalArrangement = Arrangement.spacedBy(Tokens.Space.S2),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(MyIcon.Alert, colors.statusAttention, Tokens.Size.IconSm)
                                Label("No node is online.", Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.textMuted)
                                MyButton(onOpenNodes, text = "Nodes", description = "Nodes", variant = ButtonVariant.Outline, size = ButtonSize.Sm)
                            }
                        }) else null,
                        mode = if (modes.isEmpty()) null else ({
                            OptionMenu("Mode", modes, chosenMode, { pickedMode = it })
                        }),
                        model = {
                            if (agents.isNotEmpty()) {
                                ModelPicker(
                                    ModelPickerControls(
                                        label = if (anyModel) "Automatic" else listOfNotNull(chosenOption?.name ?: agentName(chosenAgent.orEmpty()), pinned?.account?.let(::accountShortName)).joinToString(" · "),
                                        options = options,
                                        favourites = favourites.list,
                                        providers = emptyList(),
                                        chosen = chosenOption?.choice(),
                                        anyChosen = anyModel,
                                        onFavourite = favourites.toggle,
                                        onPickAny = { anyModelPicked = true; pinnedAccount = null },
                                        onSignIn = rememberModelSignIn(store),
                                        onPickModel = { picked ->
                                            if (picked.agent != chosenAgent) {
                                                pinnedAccount = null
                                            }

                                            anyModelPicked = false
                                            pickedKey = picked.key
                                        },
                                        accounts = accountRows.filter { it.agent == chosenAgent },
                                        account = pinned?.let { "$chosenAgent$AgentAccountSeparator${accountChoiceId(it)}" },
                                        onPickAccount = { picked, done ->
                                            val pickedAccount = picked?.substringAfter(AgentAccountSeparator)

                                            if (pickedAccount != null && pickedAccount.startsWith(SignInPrefix) && node != null && chosenAgent != null) {
                                                store.act {
                                                    val started = store.api.startLogin(node.id, chosenAgent, loginMethodFor(chosenAgent), pickedAccount.removePrefix(SignInPrefix))
                                                    signIn = LoginSession(started.loginId, chosenAgent, pickedAccount.removePrefix(SignInPrefix), node.name)
                                                }
                                            } else {
                                                anyModelPicked = false
                                                pinnedAccount = pickedAccount
                                            }

                                            done(null)
                                        },
                                    ),
                                )
                            }

                            effort?.let { setting ->
                                OptionMenu(setting.name, setting.choices, pickedEffort ?: setting.current, { pickedEffort = it })
                            }
                        },
                    )

                    if (node != null && nodes.isNotEmpty() && agents.isEmpty()) {
                        NoAgentNotice(node)
                    }
                }
            }
        }
    }

    if (browsing && node != null) {
        FolderBrowserDialog(store, node.id, node.name, cwd, onChoose = { cwd = it; browsing = false }, onDismiss = { browsing = false })
    }

    if (settingUpProject) {
        NewProjectDialog(store, state, onDismiss = { settingUpProject = false }, onCreated = { created ->
            chosenProject = created.id
            newProjectChosen = false
            withoutProject = false
            settingUpProject = false
        })
    }

    signIn?.let { session -> AccountSignInDialog(store, session, onClose = { signIn = null }) }
}
