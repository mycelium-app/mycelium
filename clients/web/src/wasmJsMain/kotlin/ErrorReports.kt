import mycelium.ErrorReporting
import mycelium.ErrorScrubber

@JsFun("(dsn, release, environment, user, scrub) => ({ dsn, release, environment, tunnel: '/api/v1/error-reporting/tunnel', sendDefaultPii: false, initialScope: { user: { id: user } }, beforeSend: (event) => JSON.parse(scrub(JSON.stringify(event))) })")
private external fun sentryOptions(dsn: String, release: String, environment: String, user: String, scrub: (String) -> String): JsAny

@JsFun("(capture) => { window.myceliumReportProblem = capture; }")
private external fun listenForProblems(capture: (String) -> Unit)

fun bindErrorReports(reporting: ErrorReporting?) {
    sentry.close()

    if (reporting == null) {
        return
    }

    sentry.init(sentryOptions(reporting.dsn, reporting.release, reporting.environment, reporting.user, ErrorScrubber::eventJson))
    listenForProblems { problem -> sentry.captureMessage(problem, "warning") }
}
