package mycelium

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.time.Instant
import mycelium.api.GroupIssue
import mycelium.api.IssueRef
import mycelium.api.IssueStatus
import mycelium.state.IssueContext
import mycelium.state.IssueSort
import mycelium.state.blockers
import mycelium.state.issueMatches
import mycelium.state.issueTree
import mycelium.state.parseIssueQuery
import mycelium.state.sortedIssues
import mycelium.state.utcStamp
import mycelium.state.withQualifier
import mycelium.ui.insertedAtCursor
import mycelium.ui.replacedOnce
import mycelium.ui.wrappedSelection

class GroupIssuesStateTest {
    private fun issue(number: Int, title: String, labels: List<String> = emptyList(), status: IssueStatus = IssueStatus.Reported, comments: Long = 0, created: String = "2026-12-07T11:0$number:00Z") =
        GroupIssue("i$number", "g2", number, title, labels = labels, status = status, comments = comments, createdAt = created, updatedAt = created)

    private val context = IssueContext(project = "The Platform", group = "Slop", participants = listOf("Jackdaw owner"))

    @Test
    fun aQueryReadsStateLabelsStatusAndQuotedWords() {
        val query = parseIssueQuery("is:closed label:UX status:building \"dark mode\" sheet")

        assertEquals(false, query.open)
        assertEquals(listOf("UX"), query.labels)
        assertEquals(listOf(IssueStatus.Building), query.statuses)
        assertEquals(listOf("\"dark mode\"", "sheet"), query.words)
    }

    @Test
    fun everyQualifierMustMatch() {
        val composer = issue(4, "Composer sheet has no edge in dark mode", listOf("UX", "Jackdaw"), IssueStatus.Building)

        assertEquals(true, issueMatches(parseIssueQuery("label:ux label:jackdaw project:\"The Platform\" author:\"Jackdaw owner\" group:slop dark mode"), composer, context))
        assertEquals(false, issueMatches(parseIssueQuery("label:UX status:live"), composer, context))
        assertEquals(false, issueMatches(parseIssueQuery("author:Archivist"), composer, context))
    }

    @Test
    fun aTypeQualifierMatchesTheIssuesTypeByName() {
        val composer = issue(4, "Composer sheet has no edge in dark mode")

        assertEquals(true, issueMatches(parseIssueQuery("type:bug"), composer, context.copy(type = "Bug")))
        assertEquals(false, issueMatches(parseIssueQuery("type:Feature"), composer, context.copy(type = "Bug")))
    }

    @Test
    fun subIssuesNestUnderTheirParentUntilItIsCollapsed() {
        val parent = issue(9, "Issue dependencies")
        val child = issue(10, "Blocked by and Blocks").copy(parent = IssueRef("i9", "g2", 9, "Issue dependencies"))
        val grandchild = issue(11, "Agents open issues").copy(parent = IssueRef("i10", "g2", 10, "Blocked by and Blocks"))
        val alone = issue(8, "Usage is still weird")

        val open = issueTree(listOf(parent, alone, child, grandchild))
        val folded = issueTree(listOf(parent.copy(collapsed = true), alone, child, grandchild))

        assertEquals(listOf(9 to 0, 10 to 1, 11 to 2, 8 to 0), open.map { it.issue.number to it.depth })
        assertEquals(listOf(true, true, false, false), open.map { it.hasChildren })
        assertEquals(listOf(9, 8), folded.map { it.issue.number })
    }

    @Test
    fun aSubIssueWhoseParentIsFilteredOutStandsAtTheTop() {
        val child = issue(10, "Blocked by and Blocks").copy(parent = IssueRef("i9", "g2", 9, "Issue dependencies"))

        assertEquals(listOf(10 to 0), issueTree(listOf(child)).map { it.issue.number to it.depth })
    }

    @Test
    fun onlyOpenBlockersBlockAnIssue() {
        val blocked = issue(11, "Agents open issues").copy(blockedBy = listOf(IssueRef("i10", "g2", 10, "Blocked by and Blocks"), IssueRef("i7", "g2", 7, "Done already", open = false)))

        assertEquals(listOf(10), blocked.blockers().map { it.number })
    }

    @Test
    fun choosingAFilterReplacesThatQualifierAndKeepsTheRest() {
        assertEquals("is:open sheet label:UX", withQualifier("is:open label:bug sheet", "label", "UX"))
        assertEquals("is:open sheet", withQualifier("is:open label:bug sheet", "label", null))
        assertEquals("project:\"The Platform\"", withQualifier("", "project", "The Platform"))
    }

    @Test
    fun sortingPutsNewestOrMostCommentedFirst() {
        val issues = listOf(issue(1, "One", comments = 5), issue(2, "Two"), issue(3, "Three", comments = 1))

        assertEquals(listOf(3, 2, 1), sortedIssues(issues, IssueSort.Newest).map { it.number })
        assertEquals(listOf(1, 3, 2), sortedIssues(issues, IssueSort.Comments).map { it.number })
    }

    @Test
    fun stampsShowTheClockTodayAndTheDateOtherwiseInUtc() {
        val now = Instant.parse("2026-12-07T15:00:00Z")

        assertEquals("11:31 UTC", utcStamp("2026-12-07T11:31:00Z", now))
        assertEquals("6 Dec 23:59 UTC", utcStamp("2026-12-06T23:59:00Z", now))
        assertEquals("29 Feb 2024 UTC", utcStamp("2024-02-29T08:00:00Z", now))
    }

    @Test
    fun stampsWithSecondsGiveTheTimeAloneTodayAndTheDateOnEarlierDays() {
        val now = Instant.parse("2026-12-07T15:00:00Z")

        assertEquals("13:02:39 UTC", utcStamp("2026-12-07T13:02:39Z", now, withSeconds = true))
        assertEquals("6 Dec 13:02:39 UTC", utcStamp("2026-12-06T13:02:39Z", now, withSeconds = true))
    }

    @Test
    fun dateOnlyStampsGiveTheTimeTodayAndOnlyTheDateOnEarlierDays() {
        val now = Instant.parse("2026-12-07T15:00:00Z")

        assertEquals("12:40 UTC", utcStamp("2026-12-07T12:40:10Z", now, dateOnEarlierDays = true))
        assertEquals("22 Oct", utcStamp("2026-10-22T13:02:39Z", now, dateOnEarlierDays = true))
        assertEquals("22 Oct 2025", utcStamp("2025-10-22T13:02:39Z", now, dateOnEarlierDays = true))
    }

    @Test
    fun anImageGoesInOnItsOwnLineAtTheCursor() {
        val value = TextFieldValue("See this:", TextRange(9))

        val inserted = insertedAtCursor(value, "![phone.png](uploading…#a)")

        assertEquals("See this:\n![phone.png](uploading…#a)\n", inserted.text)
        assertEquals(inserted.text.length, inserted.selection.end)
    }

    @Test
    fun anUploadedImageReplacesItsPlaceholderAndKeepsTheCursor() {
        val value = TextFieldValue("![p](uploading…#a)\nmore", TextRange(23))

        val replaced = replacedOnce(value, "![p](uploading…#a)", "![p](/api/v1/attachments/abc)")

        assertEquals("![p](/api/v1/attachments/abc)\nmore", replaced.text)
        assertEquals(34, replaced.selection.end)
    }

    @Test
    fun boldWrapsTheSelection() {
        assertEquals("make **this** bold", wrappedSelection(TextFieldValue("make this bold", TextRange(5, 9)), "**").text)
    }
}
