use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use mycelium_proto::api::ErrorBody;

const UNAVAILABLE_CLASSES: [&str; 6] = ["08", "40", "53", "55", "57", "58"];
const READ_ONLY_TRANSACTION: &str = "25006";
const MOVED_TO_ARTEFACTS: &str = "MYC01";

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    error: &'static str,
    message: String,
    cause: Option<String>,
    database_code: Option<String>,
    database_unavailable: bool,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, error: &'static str, message: impl Into<String>) -> ApiError {
        ApiError { status, error, message: message.into(), cause: None, database_code: None, database_unavailable: false }
    }

    pub fn code(&self) -> &'static str {
        self.error
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn database_code(&self) -> Option<&str> {
        self.database_code.as_deref()
    }

    pub fn database_unavailable(&self) -> bool {
        self.database_unavailable
    }

    pub fn unauthorised() -> ApiError {
        ApiError::new(StatusCode::UNAUTHORIZED, "unauthorised", "Sign in to continue.")
    }

    pub fn bad_request(error: &'static str, message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, error, message)
    }

    pub fn not_found(what: &str) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, "not_found", format!("{what} was not found. Check the address and try again."))
    }

    pub fn conflict(error: &'static str, message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, error, message)
    }

    pub fn moved_to_memories() -> ApiError {
        ApiError::conflict("moved_to_memories", "Memories is in use. Change memories in the Memories window.")
    }

    pub fn moved_to_artefacts() -> ApiError {
        ApiError::conflict("moved_to_artefacts", "This has moved to Artefacts. Change it there.")
    }

    pub fn internal(cause: impl std::fmt::Display) -> ApiError {
        let mut error = ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "Something went wrong on the server. Try again in a moment.");
        error.cause = Some(cause.to_string());

        error
    }

    pub fn into_cause(mut self) -> String {
        self.cause.take().unwrap_or_else(|| std::mem::take(&mut self.message))
    }
}

impl Drop for ApiError {
    fn drop(&mut self) {
        if let Some(cause) = self.cause.take() {
            tracing::error!("{cause}");
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(cause: sqlx::Error) -> ApiError {
        let database_code = cause.as_database_error().and_then(|error| error.code()).map(|code| code.to_string());
        if database_code.as_deref() == Some(MOVED_TO_ARTEFACTS) {
            return ApiError::moved_to_artefacts();
        }
        let database_unavailable = match (&cause, database_code.as_deref()) {
            (_, Some(code)) => code == READ_ONLY_TRANSACTION || UNAVAILABLE_CLASSES.iter().any(|class| code.starts_with(class)),
            (sqlx::Error::Io(_) | sqlx::Error::Tls(_) | sqlx::Error::Protocol(_) | sqlx::Error::PoolTimedOut | sqlx::Error::PoolClosed | sqlx::Error::WorkerCrashed, None) => true,
            _ => false,
        };
        let mut error = ApiError::internal(cause);
        error.database_code = database_code;
        error.database_unavailable = database_unavailable;

        error
    }
}

impl IntoResponse for ApiError {
    fn into_response(mut self) -> Response {
        let message = std::mem::take(&mut self.message);

        (self.status, Json(ErrorBody { error: self.error.to_string(), message })).into_response()
    }
}

#[cfg(test)]
pub(crate) fn errors_reported_by(run: impl FnOnce()) -> Vec<String> {
    use tracing_subscriber::layer::SubscriberExt;

    let events = sentry::test::with_captured_events(|| {
        let reporting = mycelium_reporting::errors();
        let _reporting = tracing::subscriber::set_default(tracing_subscriber::registry().with(reporting));

        run();
    });

    events.into_iter().map(|event| event.message.unwrap_or_default()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_internal_error_is_reported_once_with_its_cause_whether_it_is_answered_or_set_aside() {
        let answered = errors_reported_by(|| {
            let response = ApiError::internal("pool timed out while waiting for an open connection").into_response();

            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        });
        let set_aside = errors_reported_by(|| {
            let shown = ApiError::internal("pool timed out while waiting for an open connection").message().to_string();

            assert_eq!(shown, "Something went wrong on the server. Try again in a moment.");
        });

        assert_eq!(answered, ["pool timed out while waiting for an open connection"]);
        assert_eq!(set_aside, ["pool timed out while waiting for an open connection"]);
    }

    #[test]
    fn an_error_whose_cause_was_taken_is_not_reported_again() {
        let reported = errors_reported_by(|| {
            let cause = ApiError::internal("pool timed out while waiting for an open connection").into_cause();

            assert_eq!(cause, "pool timed out while waiting for an open connection");
        });

        assert!(reported.is_empty(), "{reported:?}");
    }
}
