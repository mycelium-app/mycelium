use sentry::protocol::{Event, Value};
use sentry::{ClientOptions, Envelope, Transport, TransportFactory, TransportOptions};
use std::sync::{Arc, Once, OnceLock, RwLock};
use std::time::Duration;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::Layer;

const REDACTED: &str = "[redacted]";
const SECRET_PREFIXES: [&str; 10] = ["myc_", "ghp_", "gho_", "ghs_", "ghu_", "github_pat_", "glpat-", "sk-", "xoxb-", "xoxp-"];
const SECRET_NAMES: [&str; 10] = ["token", "access_token", "refresh_token", "code", "state", "key", "secret", "password", "authorization", "cookie"];
const CERTIFICATE_CHECKS: &str = "rustls_platform_verifier";
const UNSET_DSN: &str = "https://unset@reporting.invalid/0";

pub struct Reporting {
    pub dsn: String,
    pub release: String,
    pub environment: String,
}

struct Bound {
    transport: Arc<dyn Transport>,
    release: String,
    environment: String,
}

#[derive(Default)]
struct Switch {
    bound: RwLock<Option<Arc<Bound>>>,
}

impl Switch {
    fn current(&self) -> Option<Arc<Bound>> {
        self.bound.read().ok().and_then(|bound| bound.clone())
    }
}

impl Transport for Switch {
    fn send_envelope(&self, envelope: Envelope) {
        if let Some(bound) = self.current() {
            bound.transport.send_envelope(envelope);
        }
    }

    fn flush(&self, timeout: Duration) -> bool {
        self.current().is_none_or(|bound| bound.transport.flush(timeout))
    }

    fn shutdown(&self, timeout: Duration) -> bool {
        self.current().is_none_or(|bound| bound.transport.shutdown(timeout))
    }
}

struct ToSwitch;

impl TransportFactory for ToSwitch {
    fn create_transport_with_options(&self, _: TransportOptions) -> Arc<dyn Transport> {
        switch().clone()
    }
}

fn switch() -> &'static Arc<Switch> {
    static SWITCH: OnceLock<Arc<Switch>> = OnceLock::new();

    SWITCH.get_or_init(Arc::default)
}

fn bind_client_once() {
    static BOUND: Once = Once::new();

    BOUND.call_once(|| {
        let mut options = ClientOptions::default();
        options.dsn = UNSET_DSN.parse().ok();
        options.send_default_pii = false;
        options.attach_stacktrace = true;
        options.transport = Some(Arc::new(ToSwitch));
        options.before_send = Some(Arc::new(|mut event| {
            let bound = switch().current()?;
            event.release = Some(bound.release.trim_start_matches('v').to_string().into());
            event.environment = Some(bound.environment.clone().into());

            Some(scrubbed_event(event))
        }));

        sentry::Hub::main().bind_client(Some(Arc::new(sentry::Client::from(sentry::apply_defaults(options)))));
    });
}

pub fn options(reporting: &Reporting) -> ClientOptions {
    let mut options = ClientOptions::default();
    options.dsn = reporting.dsn.parse().ok();
    options.release = Some(reporting.release.trim_start_matches('v').to_string().into());
    options.environment = Some(reporting.environment.clone().into());
    options.send_default_pii = false;
    options.attach_stacktrace = true;
    options.before_send = Some(Arc::new(|event| Some(scrubbed_event(event))));

    options
}

pub fn bind(reporting: Option<&Reporting>) {
    let bound = reporting.and_then(|reporting| {
        let transport = TransportOptions::try_from_client_options(&options(reporting))?;

        Some(Arc::new(Bound { transport: sentry::transports::DefaultTransportFactory.create_transport_with_options(transport), release: reporting.release.clone(), environment: reporting.environment.clone() }))
    });

    bind_client_once();

    if let Ok(mut current) = switch().bound.write() {
        *current = bound;
    }
}

pub fn errors<S: tracing::Subscriber + for<'a> LookupSpan<'a>>() -> impl Layer<S> {
    let left_to_the_caller = Targets::new().with_default(LevelFilter::ERROR).with_target(CERTIFICATE_CHECKS, LevelFilter::OFF);

    sentry::integrations::tracing::ErrorLayer::new().with_filter(left_to_the_caller)
}

pub fn scrubbed_event(mut event: Event<'static>) -> Event<'static> {
    if let Some(user) = event.user.as_mut() {
        user.email = None;
        user.ip_address = None;
        user.username = None;
        user.other.clear();
    }

    event.message = event.message.map(|message| scrubbed_text(&message));
    if let Some(entry) = event.logentry.as_mut() {
        entry.message = scrubbed_text(&entry.message);
        entry.params = entry.params.iter().map(scrubbed_value).collect();
    }

    for exception in event.exception.values.iter_mut() {
        exception.value = exception.value.as_deref().map(scrubbed_text);
    }

    for breadcrumb in event.breadcrumbs.values.iter_mut() {
        breadcrumb.message = breadcrumb.message.as_deref().map(scrubbed_text);
        breadcrumb.data = std::mem::take(&mut breadcrumb.data).into_iter().map(|(name, value)| scrubbed_field(name, &value)).collect();
    }

    if let Some(request) = event.request.as_mut() {
        request.data = None;
        request.cookies = None;
        request.headers.clear();
        request.env.clear();
        request.query_string = request.query_string.as_deref().map(scrubbed_text);
        request.url = request.url.take().and_then(|url| scrubbed_text(url.as_str()).parse().ok());
    }

    event.extra = std::mem::take(&mut event.extra).into_iter().map(|(name, value)| scrubbed_field(name, &value)).collect();
    event.tags = std::mem::take(&mut event.tags).into_iter().map(|(name, value)| (name, scrubbed_text(&value))).collect();
    event
}

pub fn scrubbed_value(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(scrubbed_text(text)),
        Value::Array(items) => Value::Array(items.iter().map(scrubbed_value).collect()),
        Value::Object(fields) => Value::Object(fields.iter().map(|(name, value)| scrubbed_field(name.clone(), value)).collect()),
        other => other.clone(),
    }
}

fn scrubbed_field(name: String, value: &Value) -> (String, Value) {
    if secret_name(&name) {
        return (name, Value::String(REDACTED.into()));
    }

    let scrubbed = scrubbed_value(value);

    (name, scrubbed)
}

fn secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();

    SECRET_NAMES.contains(&name.as_str())
}

pub fn scrubbed_text(text: &str) -> String {
    let mut after_bearer = false;

    text.split(' ')
        .map(|word| {
            let follows_bearer = after_bearer;
            after_bearer = word.eq_ignore_ascii_case("bearer");

            if follows_bearer || SECRET_PREFIXES.iter().any(|prefix| word.trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(prefix)) || email(word) {
                return REDACTED.to_string();
            }

            scrubbed_query(word)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn email(word: &str) -> bool {
    let Some((local, domain)) = word.split_once('@') else { return false };
    let local = local.trim_start_matches(|c: char| !c.is_alphanumeric());
    let domain = domain.trim_end_matches(|c: char| !c.is_alphanumeric());

    !local.is_empty() && local.chars().all(|c| c.is_alphanumeric() || "._%+-".contains(c)) && domain.contains('.') && domain.chars().all(|c| c.is_alphanumeric() || ".-".contains(c))
}

fn scrubbed_query(word: &str) -> String {
    let (address, query) = word.split_once('?').map_or(("", word), |(address, query)| (address, query));
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, _)) if secret_name(name) => format!("{name}={REDACTED}"),
            _ => pair.to_string(),
        })
        .collect();
    let joined = pairs.join("&");

    if word.contains('?') {
        format!("{address}?{joined}")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_carries_no_token_email_or_request_body() {
        let reporting = Reporting { dsn: "https://public@errors.example.com/1".into(), release: "0.34.134".into(), environment: "production".into() };
        let events = sentry::test::with_captured_events_options(
            || {
                sentry::add_breadcrumb(sentry::Breadcrumb { message: Some("signed in as sam@example.com".into()), ..Default::default() });
                sentry::configure_scope(|scope| scope.set_extra("token", "myc_0123456789abcdef".into()));
                sentry::capture_message("Bearer myc_0123456789abcdef refused for alex@example.org at /api?token=ghp_0123456789", sentry::Level::Error);
            },
            options(&reporting),
        );
        let sent = serde_json::to_string(&events).unwrap();

        assert_eq!(events.len(), 1);
        assert!(!sent.contains("myc_0123456789abcdef"));
        assert!(!sent.contains("ghp_0123456789"));
        assert!(!sent.contains("sam@example.com"));
        assert!(!sent.contains("alex@example.org"));
        assert_eq!(events[0].release.as_deref(), Some("0.34.134"));
        assert_eq!(events[0].environment.as_deref(), Some("production"));
    }

    #[test]
    fn a_request_body_cookie_and_headers_never_leave() {
        let mut request = sentry::protocol::Request::default();
        request.data = Some("{\"text\":\"private message\"}".into());
        request.cookies = Some("session=abc".into());
        request.headers.insert("Authorization".into(), "Bearer abc".into());
        let mut event = Event::default();
        event.request = Some(request);

        let scrubbed = scrubbed_event(event);
        let request = scrubbed.request.unwrap();

        assert_eq!(request.data, None);
        assert_eq!(request.cookies, None);
        assert!(request.headers.is_empty());
    }
}
