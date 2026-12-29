use crate::common::{Server, eventually};
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub struct Artefacts {
    pub url: String,
    cookie: String,
    http: reqwest::Client,
    process: Child,
}

impl Artefacts {
    pub async fn start(mycelium: &Server) -> Artefacts {
        let folder = std::env::var("MYCELIUM_TEST_ARTEFACTS").expect("set MYCELIUM_TEST_ARTEFACTS to the folder of the Artefacts repository");
        let mut process = Command::new("mise")
            .args(["exec", "--", "node", "tools/test-server.mjs"])
            .current_dir(folder)
            .env("MYCELIUM_URL", &mycelium.base)
            .env("PAGES_DOMAIN", "pages.example.com")
            .env_remove("PORT")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
        let (ready, lines) = tokio::task::spawn_blocking(move || {
            let ready = lines.by_ref().map_while(Result::ok).find_map(|line| serde_json::from_str::<Value>(&line).ok().filter(|line| line["url"].is_string()));

            (ready, lines)
        })
        .await
        .unwrap();

        std::thread::spawn(move || lines.map_while(Result::ok).for_each(drop));

        let ready = ready.expect("the Artefacts test server did not start");

        Artefacts { url: ready["url"].as_str().unwrap().to_string(), cookie: ready["cookie"].as_str().unwrap().to_string(), http: reqwest::Client::new(), process }
    }

    pub async fn connect(&self, mycelium: &Server) {
        let (status, started) = mycelium.user.json(mycelium.user.post("/api/v1/artefacts-app/connect").json(&json!({"origin": self.url}))).await;
        assert_eq!(status, 200, "{started}");

        let authorize = url::Url::parse(started["authorize_url"].as_str().unwrap()).unwrap();
        let request: Map<String, Value> = authorize.query_pairs().map(|(name, value)| (name.into_owned(), Value::String(value.into_owned()))).collect();
        let (status, answered) = self.send(reqwest::Method::POST, "/api/oauth/authorization", json!({"request": request, "allow": true})).await;
        assert_eq!(status, 200, "{answered}");

        let returned = self.http.get(answered["address"].as_str().unwrap()).send().await.unwrap();
        let status = returned.status();
        let page = returned.text().await.unwrap();
        assert_eq!(status, 200, "{page}");
    }

    pub async fn move_to(&self, mycelium: &Server) -> Value {
        let (status, body) = mycelium.user.json(mycelium.user.post("/api/v1/artefacts-app/move")).await;
        assert_eq!(status, 202, "{body}");

        let ended = eventually("the move to end", || async {
            let status = mycelium.user.json(mycelium.user.get("/api/v1/artefacts-app")).await.1;

            (status["move_state"] != "moving").then_some(status)
        })
        .await;
        assert_eq!(ended["move_state"], "done", "{ended}");

        ended
    }

    pub async fn send(&self, method: reqwest::Method, path: &str, body: Value) -> (u16, Value) {
        let request = self.http.request(method, format!("{}{path}", self.url)).header("cookie", &self.cookie).header("origin", &self.url);
        let request = if body.is_null() { request } else { request.json(&body) };
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();

        (status, response.json().await.unwrap_or(Value::Null))
    }

    pub async fn read(&self, path: &str) -> Value {
        let (status, body) = self.send(reqwest::Method::GET, path, Value::Null).await;
        assert_eq!(status, 200, "{body}");

        body
    }

    pub async fn content(&self, id: &str) -> (String, Vec<u8>) {
        let response = self.http.get(format!("{}/api/artefacts/{id}/versions/latest/content", self.url)).header("cookie", &self.cookie).send().await.unwrap();
        assert_eq!(response.status(), 200);

        let media_type = response.headers()["content-type"].to_str().unwrap().to_string();

        (media_type, response.bytes().await.unwrap().to_vec())
    }
}

impl Drop for Artefacts {
    fn drop(&mut self) {
        Command::new("kill").args(["-TERM", &self.process.id().to_string()]).status().ok();

        for _ in 0..100 {
            if matches!(self.process.try_wait(), Ok(Some(_))) {
                return;
            }

            std::thread::sleep(Duration::from_millis(100));
        }

        self.process.kill().ok();
        self.process.wait().ok();
    }
}
