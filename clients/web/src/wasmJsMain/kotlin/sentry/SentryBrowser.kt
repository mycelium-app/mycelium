@file:JsModule("@sentry/browser")

package sentry

external fun init(options: JsAny)

external fun close(): JsAny

external fun captureMessage(message: String, level: String): String
