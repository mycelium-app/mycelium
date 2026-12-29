use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Request, State};
use axum::http::header::{CONTENT_TYPE, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::routing::get;
use futures_util::stream;
use mycelium_artifacts::Config;
use reqwest::Method;
use reqwest::redirect::Policy;
use serde_json::json;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;

const DOMAIN: &str = "artifacts.test";
const HOST_TOKEN: &str = "host-token";
const NETWORK_TOKEN: &str = "atlas-network-token";
const UNREACHABLE: &str = "http://127.0.0.1:1";

enum ServedBy {
    Mycelium,
    Artefacts,
    UnreachableArtefacts,
}

struct Arrived {
    method: String,
    target: String,
    headers: HeaderMap,
    body: Bytes,
}

#[derive(Clone, Default)]
struct Far {
    arrived: Arc<Mutex<Vec<Arrived>>>,
    send_the_rest: Arc<Notify>,
}

async fn far_side(State(far): State<Far>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let path = parts.uri.path().to_string();
    far.arrived.lock().unwrap().push(Arrived { method: parts.method.to_string(), target: parts.uri.to_string(), headers: parts.headers, body });

    match path.as_str() {
        "/moved" => (StatusCode::FOUND, [(LOCATION, "https://elsewhere.example.com/here")]).into_response(),
        "/refused" => (StatusCode::FORBIDDEN, [(CONTENT_TYPE, "text/html")], "<p>Mycelium has to connect to Artefacts again.</p>").into_response(),
        "/private" => (StatusCode::FORBIDDEN, [(CONTENT_TYPE, "text/html")], "<p>You cannot open this</p>").into_response(),
        "/_site/changes" => {
            let parts = stream::unfold((0, far.send_the_rest), |(sent, send_the_rest)| async move {
                match sent {
                    0 => Some((Ok::<_, Infallible>("first"), (1, send_the_rest))),
                    1 => {
                        send_the_rest.notified().await;

                        Some((Ok("second"), (2, send_the_rest)))
                    }
                    _ => None,
                }
            });

            Body::from_stream(parts).into_response()
        }
        _ => (StatusCode::CREATED, AppendHeaders([(SET_COOKIE, "artefacts_site=one; Path=/"), (SET_COOKIE, "second=two; Path=/")]), "from Artefacts").into_response(),
    }
}

async fn listen(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });

    base
}

struct Harness {
    base: String,
    far: Far,
    far_base: String,
    http: reqwest::Client,
}

impl Harness {
    async fn start(served_by: ServedBy) -> Harness {
        let far = Far::default();
        let far_base = listen(Router::new().fallback(far_side).with_state(far.clone())).await;
        let origin = match served_by {
            ServedBy::Mycelium => None,
            ServedBy::Artefacts => Some(far_base.clone()),
            ServedBy::UnreachableArtefacts => Some(UNREACHABLE.to_string()),
        };
        let control = Router::new()
            .route(
                "/internal/artifacts/forward/{slug}",
                get(move |Path(_): Path<String>| {
                    let origin = origin.clone();

                    async move {
                        match origin {
                            Some(origin) => axum::Json(json!({"origin": origin, "token": NETWORK_TOKEN})).into_response(),
                            None => StatusCode::NO_CONTENT.into_response(),
                        }
                    }
                }),
            )
            .route("/internal/artifacts/by-slug/{slug}", get(|| async { axum::Json(json!({"kind": "markdown", "title": "Orion", "public": true})) }))
            .route("/internal/artifacts/by-slug/{slug}/content", get(|| async { "Mycelium's own copy" }));
        let control_url = listen(control).await;

        Harness { base: Harness::artifact_host(control_url).await, far, far_base, http: reqwest::Client::builder().redirect(Policy::none()).build().unwrap() }
    }

    async fn artifact_host(control_url: String) -> String {
        let config = Config {
            domain: DOMAIN.into(),
            control_url,
            host_token: HOST_TOKEN.into(),
            oidc: None,
            listen: "127.0.0.1:0".parse().unwrap(),
            editor_dir: "/nonexistent".into(),
            pdfjs_dir: "/nonexistent".into(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(mycelium_artifacts::run(config, listener));

        base
    }

    fn request(&self, method: Method, host: &str, path: &str) -> reqwest::RequestBuilder {
        self.http.request(method, format!("{}{path}", self.base)).header("host", host)
    }

    async fn get(&self, path: &str) -> reqwest::Response {
        self.request(Method::GET, &format!("orion.{DOMAIN}"), path).send().await.unwrap()
    }
}

#[tokio::test]
async fn a_request_arrives_at_artefacts_as_the_visitor_sent_it() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let response = harness
        .request(Method::PUT, &format!("Orion.{DOMAIN}:443"), "/a%20page/sub?x=1&y=%2F")
        .header("cookie", "myc_artifacts=secret-session; artefacts_site=visitor")
        .header("x-forwarded-for", "203.0.113.7")
        .header("x-forwarded-proto", "https")
        .header("x-artefacts-host", "spoofed.example.com")
        .header("x-artefacts-connection", "spoofed")
        .header("connection", "x-private-hop")
        .header("x-private-hop", "stays here")
        .body("the body")
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
    let arrived = harness.far.arrived.lock().unwrap();
    let request = &arrived[0];
    let header = |name: &str| request.headers.get_all(name).iter().map(|value| value.to_str().unwrap()).collect::<Vec<_>>();
    assert_eq!((request.method.as_str(), request.target.as_str(), request.body.as_ref()), ("PUT", "/a%20page/sub?x=1&y=%2F", b"the body".as_ref()));
    assert_eq!(header("host"), [harness.far_base.trim_start_matches("http://")]);
    assert_eq!(header("x-artefacts-host"), [format!("orion.{DOMAIN}")]);
    assert_eq!(header("x-artefacts-connection"), [NETWORK_TOKEN]);
    assert_eq!(header("x-forwarded-for"), ["203.0.113.7"]);
    assert_eq!(header("x-forwarded-proto"), ["https"]);
    assert_eq!(header("cookie"), ["artefacts_site=visitor"]);
    assert!(header("x-private-hop").is_empty());
}

#[tokio::test]
async fn every_cookie_comes_back_and_the_connection_token_does_not() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let response = harness.get("/").await;

    let cookies: Vec<_> = response.headers().get_all("set-cookie").iter().map(|value| value.to_str().unwrap().to_string()).collect();
    assert_eq!(cookies, ["artefacts_site=one; Path=/", "second=two; Path=/"]);
    assert!(response.headers().get("x-artefacts-connection").is_none());
    assert_eq!(response.text().await.unwrap(), "from Artefacts");
}

#[tokio::test]
async fn a_redirect_is_passed_on_to_the_visitor_and_not_followed() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let response = harness.get("/moved").await;

    assert_eq!((response.status(), response.headers()["location"].to_str().unwrap()), (StatusCode::FOUND, "https://elsewhere.example.com/here"));
}

#[tokio::test]
async fn the_first_part_of_a_streamed_answer_arrives_before_the_second_is_sent() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let mut response = harness.get("/_site/changes").await;
    let first = tokio::time::timeout(Duration::from_secs(5), response.chunk()).await.expect("the first part was held back").unwrap().unwrap();
    harness.far.send_the_rest.notify_one();
    let second = response.chunk().await.unwrap().unwrap();

    assert_eq!((first.as_ref(), second.as_ref()), (b"first".as_ref(), b"second".as_ref()));
}

#[tokio::test]
async fn the_apex_host_is_forwarded_too() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let response = harness.request(Method::GET, DOMAIN, "/_auth/login").send().await.unwrap();

    assert_eq!(response.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn the_health_check_is_answered_by_the_artefact_host_itself() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let response = harness.get("/healthz").await;

    assert_eq!(response.text().await.unwrap(), "ok");
}

#[tokio::test]
async fn mycelium_serves_its_own_page_while_artefacts_is_not_in_use() {
    let harness = Harness::start(ServedBy::Mycelium).await;

    let response = harness.get("/").await;

    assert!(response.text().await.unwrap().contains("own copy"));
    assert!(harness.far.arrived.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_artefacts_that_cannot_be_reached_or_refuses_mycelium_shows_that_the_page_could_not_be_loaded() {
    let unreachable = Harness::start(ServedBy::UnreachableArtefacts).await;
    let refusing = Harness::start(ServedBy::Artefacts).await;

    for response in [unreachable.get("/").await, refusing.get("/refused").await] {
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let page = response.text().await.unwrap();
        assert!(page.contains("This page could not be loaded"), "{page}");
        assert!(page.contains("Artefacts cannot be reached. Try again in a minute."), "{page}");
        assert!(!page.contains(NETWORK_TOKEN) && !page.contains("own copy"), "{page}");
    }
}

#[tokio::test]
async fn a_page_artefacts_does_not_let_the_visitor_open_is_passed_on_as_it_is() {
    let harness = Harness::start(ServedBy::Artefacts).await;

    let response = harness.get("/private").await;

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(response.text().await.unwrap(), "<p>You cannot open this</p>");
}

#[tokio::test]
async fn a_control_plane_from_before_artefacts_still_has_its_pages_served() {
    let control = Router::new()
        .route("/internal/artifacts/by-slug/{slug}", get(|| async { axum::Json(json!({"kind": "markdown", "title": "Orion", "public": true})) }))
        .route("/internal/artifacts/by-slug/{slug}/content", get(|| async { "Mycelium's own copy" }))
        .fallback(|| async { axum::response::Html("<p>The web app</p>") });
    let base = Harness::artifact_host(listen(control).await).await;

    let response = reqwest::Client::new().get(&base).header("host", format!("orion.{DOMAIN}")).send().await.unwrap();

    assert!(response.text().await.unwrap().contains("own copy"));
}

#[tokio::test]
async fn a_control_plane_that_cannot_be_reached_is_said_so() {
    let base = Harness::artifact_host(UNREACHABLE.to_string()).await;

    let response = reqwest::Client::new().get(&base).header("host", format!("orion.{DOMAIN}")).send().await.unwrap();

    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert!(response.text().await.unwrap().contains("could not reach the control plane"));
}
