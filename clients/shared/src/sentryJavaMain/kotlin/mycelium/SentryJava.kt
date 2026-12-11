package mycelium

import io.sentry.SentryEvent
import io.sentry.SentryOptions
import io.sentry.protocol.User

fun configureSentry(options: SentryOptions, reporting: ErrorReporting) {
    options.dsn = reporting.dsn
    options.release = reporting.release
    options.environment = reporting.environment
    options.isSendDefaultPii = false
    options.beforeSend = SentryOptions.BeforeSendCallback { event, _ -> scrubbed(event).also { it.user = (it.user ?: User()).apply { id = reporting.user } } }
}

fun scrubbed(event: SentryEvent): SentryEvent {
    event.message?.let { message ->
        message.formatted = message.formatted?.let(ErrorScrubber::text)
        message.message = message.message?.let(ErrorScrubber::text)
        message.params = message.params?.map(ErrorScrubber::text)
    }
    event.exceptions?.forEach { exception -> exception.value = exception.value?.let(ErrorScrubber::text) }
    event.breadcrumbs?.forEach { breadcrumb ->
        breadcrumb.message = breadcrumb.message?.let(ErrorScrubber::text)
        breadcrumb.data.keys.toList().forEach { key -> breadcrumb.removeData(key) }
    }
    event.request?.let { request ->
        request.data = null
        request.cookies = null
        request.headers = null
        request.envs = null
        request.queryString = request.queryString?.let(ErrorScrubber::text)
        request.url = request.url?.let(ErrorScrubber::text)
    }
    event.user?.let { user ->
        user.email = null
        user.ipAddress = null
        user.username = null
        user.data = null
    }
    event.extras?.toMap()?.forEach { (key, value) -> event.setExtra(key, ErrorScrubber.text(value.toString())) }
    event.tags?.toMap()?.forEach { (key, value) -> event.setTag(key, ErrorScrubber.text(value)) }

    return event
}
