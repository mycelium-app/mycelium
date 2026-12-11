use chrono::TimeZone;
use chrono::Utc;
use mycelium_control::test_support::integrations::Credentials;
use serde_json::json;
use url::Url;
use mycelium_control::test_support::caldav::*;

fn calendar_at(href: &str) -> Calendar {
    Calendar { href: Url::parse(href).unwrap(), name: "Work".to_string(), colour: None, read_only: false }
}

#[test]
fn an_event_href_on_another_host_is_refused_even_when_its_path_matches() {
    let calendars = [calendar_at("http://cal.example.com/sam/work/")];

    assert!(event_url(&calendars, "http://evil.example.net/sam/work/a.ics").is_err());
    assert!(event_url(&calendars, "http://cal.example.com:8443/sam/work/a.ics").is_err());
    assert!(event_url(&calendars, "/sam/work/a.ics").is_ok());
    assert!(event_url(&calendars, "http://cal.example.com/sam/work/a.ics").is_ok());
}

async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();

    tokio::spawn(async move { axum::serve(listener, router).await });

    format!("http://127.0.0.1:{}", address.port())
}

#[tokio::test]
async fn a_redirect_to_another_origin_does_not_carry_the_app_password() {
    use std::sync::{Arc, Mutex};

    let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let recorded = seen.clone();
    let target = serve(axum::Router::new().fallback(move |headers: axum::http::HeaderMap| {
        let recorded = recorded.clone();

        async move {
            recorded.lock().unwrap().push(headers.get("authorization").and_then(|value| value.to_str().ok()).map(str::to_string));

            "ok"
        }
    }))
    .await;
    let destination = format!("{target}/landing");
    let front = serve(axum::Router::new().fallback(move || {
        let destination = destination.clone();

        async move { axum::response::Redirect::temporary(&destination) }
    }))
    .await;
    let credentials = Credentials { address: front.clone(), account: "sam".into(), secret: "app-password".into(), settings: json!({}), session: None };
    let http = mycelium_control::test_support::outbound::client().unwrap();
    let response = send_once(&http, &credentials, &reqwest::Method::GET, &Url::parse(&front).unwrap(), &[], &None).await.ok().unwrap();

    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(*seen.lock().unwrap(), vec![None]);
}

#[test]
fn a_calendar_without_write_privileges_is_read_only() {
    let body = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/sam/family/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>Family</d:displayname><d:current-user-privilege-set><d:privilege><d:read/></d:privilege></d:current-user-privilege-set></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
    let calendars = calendars_in(body, &Url::parse("http://cal.example.com/sam/").unwrap());

    assert_eq!(calendars.len(), 1);
    assert!(calendars[0].read_only);
    assert_eq!(calendars[0].name, "Family");
}

#[test]
fn an_event_is_read_with_unfolded_escaped_text_and_all_day_dates() {
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Lunch\\, with\r\n  Sam\r\nDTSTART;VALUE=DATE:20260302\r\nDTEND;VALUE=DATE:20260303\r\nBEGIN:VALARM\r\nSUMMARY:ignored\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let events = events_in(ics, "Home", "/a.ics", Some("\"1\""));

    assert_eq!(events[0]["summary"], "Lunch, with Sam");
    assert_eq!(events[0]["start"], "2026-03-02");
    assert_eq!(events[0]["all_day"], true);
}

#[test]
fn a_local_time_is_read_in_the_given_time_zone() {
    let when = parse_when("2026-07-01T09:00:00", Some("Europe/London")).unwrap();

    assert_eq!(when, When::Instant(Utc.with_ymd_and_hms(2026, 7, 1, 8, 0, 0).unwrap()));
}
