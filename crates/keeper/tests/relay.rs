use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use mycelium_keeper::relay::{KeyHeader, Relay, serve};
use mycelium_keeper::run;
use std::sync::{Arc, Mutex};

const KEY: &str = "placeholder-provider-key-5521";

struct Provider {
    address: String,
    asked: Arc<Mutex<Vec<(String, Option<String>)>>>,
}

impl Provider {
    async fn start(answer: fn() -> Response) -> Provider {
        let asked: Arc<Mutex<Vec<(String, Option<String>)>>> = Arc::default();
        let seen = asked.clone();
        let router = Router::new().fallback(move |request: Request| {
            let key = request.headers().get(header::AUTHORIZATION).map(|value| value.to_str().unwrap().to_string());
            seen.lock().unwrap().push((request.uri().path().to_string(), key));

            async move { answer() }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        Provider { address, asked }
    }

    fn relay(&self) -> Relay {
        Relay { name: "Example models".into(), address: format!("{}/v1", self.address), key_header: KeyHeader::Bearer, key: Some(KEY.into()) }
    }

    fn asked(&self) -> Vec<(String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }
}

async fn raw(url: &str, target: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let host = url.strip_prefix("http://").unwrap().split('/').next().unwrap();
    let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
    stream.write_all(format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();

    answer.lines().next().unwrap_or_default().to_string()
}

fn token(url: &str) -> &str {
    url.rsplit('/').next().unwrap()
}

#[tokio::test]
async fn it_listens_on_loopback_and_refuses_a_request_without_the_chats_token() {
    let provider = Provider::start(|| "hello".into_response()).await;
    let serving = serve(provider.relay()).await.unwrap();
    let root = serving.url.trim_end_matches(token(&serving.url)).to_string();

    let without = reqwest::get(format!("{root}models")).await.unwrap().status();
    let wrong = reqwest::get(format!("{root}00000000000000000000000000000000/models")).await.unwrap().status();
    let longer = reqwest::get(format!("{}0/models", serving.url)).await.unwrap().status();

    assert!(serving.url.starts_with("http://127.0.0.1:"), "{}", root);
    assert_eq!((without, wrong, longer), (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND, StatusCode::NOT_FOUND));
    assert_eq!(provider.asked(), []);
}

#[tokio::test]
async fn a_request_cannot_leave_the_providers_address() {
    let provider = Provider::start(|| "hello".into_response()).await;
    let serving = serve(provider.relay()).await.unwrap();
    let chat = format!("/{}", token(&serving.url));

    let above = raw(&serving.url, &format!("{chat}/../admin")).await;
    let encoded = raw(&serving.url, &format!("{chat}/%2e%2e/admin")).await;
    let elsewhere = raw(&serving.url, &format!("{chat}@other.example.com/models")).await;
    let allowed = raw(&serving.url, &format!("{chat}/@other.example.com/models")).await;

    assert!([&above, &encoded, &elsewhere].iter().all(|answer| answer.contains("404")), "{above} {encoded} {elsewhere}");
    assert!(allowed.contains("200"), "{allowed}");
    assert_eq!(provider.asked(), [("/v1/@other.example.com/models".to_string(), Some(format!("Bearer {KEY}")))]);
}

#[tokio::test]
async fn a_redirect_is_handed_back_and_never_followed() {
    let provider = Provider::start(|| (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, "/elsewhere")]).into_response()).await;
    let serving = serve(provider.relay()).await.unwrap();
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();

    let answer = http.get(format!("{}/models", serving.url)).send().await.unwrap();

    assert_eq!(answer.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(provider.asked().len(), 1);
}

#[tokio::test]
async fn a_key_the_provider_repeats_is_hidden_in_errors_headers_and_streams() {
    let refusing = Provider::start(|| (StatusCode::UNAUTHORIZED, [("x-asked-with", KEY)], format!("{KEY} is not a valid key")).into_response()).await;
    let streaming = Provider::start(|| {
        let (first, second) = KEY.split_at(9);
        let pieces = [format!("data: {first}"), format!("{second} data: placeholder")].map(|piece| Ok::<Bytes, std::io::Error>(piece.into()));

        Body::from_stream(futures_util::stream::iter(pieces)).into_response()
    })
    .await;
    let refused_by = serve(refusing.relay()).await.unwrap();
    let streamed_by = serve(streaming.relay()).await.unwrap();

    let refused = reqwest::get(format!("{}/models", refused_by.url)).await.unwrap();
    let streamed = reqwest::get(format!("{}/models", streamed_by.url)).await.unwrap().text().await.unwrap();

    assert!(refused.headers().get("x-asked-with").is_none());
    assert_eq!(refused.text().await.unwrap(), "[key] is not a valid key");
    assert_eq!(streamed, "data: [key] data: placeholder");
}

#[tokio::test]
async fn the_token_stops_working_when_the_agent_ends_and_is_in_no_journal_or_log() {
    let provider = Provider::start(|| "hello".into_response()).await;
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let noted = outside.path().join("url");
    let script = format!("printf '%s' \"$MYCELIUM_RELAY_URL\" > '{}'; env >&2; echo \"{{\\\"url\\\":\\\"$MYCELIUM_RELAY_URL\\\"}}\"", noted.display());

    run(dir.path().to_path_buf(), vec!["sh".into(), "-c".into(), script], Some(provider.relay()), None).await.unwrap();

    let url = std::fs::read_to_string(noted).unwrap();
    let journal = std::fs::read_to_string(dir.path().join("journal.jsonl")).unwrap();
    let log = std::fs::read_to_string(dir.path().join("stderr.log")).unwrap();
    assert!(reqwest::get(format!("{url}/models")).await.is_err(), "the relay still answers");
    assert!(journal.contains("/[relay]") && log.contains("/[relay]"), "{journal} {log}");
    assert!(![&journal, &log].iter().any(|text| text.contains(token(&url)) || text.contains(KEY)));
    assert_eq!(provider.asked(), []);
}
