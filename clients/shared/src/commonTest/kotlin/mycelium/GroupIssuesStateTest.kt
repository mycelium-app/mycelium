package mycelium

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.time.Instant
import mycelium.api.GroupIssue
import mycelium.api.IssueStatus
import mycelium.state.IssueContext
import mycelium.state.IssueSort
import mycelium.state.issueMatches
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
