use serde_json::{Value, json};
use std::process::Command;
use std::time::Duration;

pub const API_KEY: &str = "bridge-key-1";

const SERVER_PASSWORD: &str = "server-password-1";
const SERVER_IMAGE: &str = "actualbudget/actual-server:26.12.0-alpine";
const BRIDGE_IMAGE: &str = "jhonderson/actual-http-api:26.12.0";
const STARTUP: Duration = Duration::from_secs(240);
const ENCRYPT: &str = r#"
const api = require("@actual-app/api");
(async () => {
  const [syncId, password] = process.argv.slice(1);
  await api.init({ dataDir: require("fs").mkdtempSync("/tmp/encrypt-"), serverURL: process.env.ACTUAL_SERVER_URL, password: process.env.ACTUAL_SERVER_PASSWORD });
  await api.downloadBudget(syncId);
  const made = await api.internal.send("key-make", { password });
  if (made && made.error) throw new Error(JSON.stringify(made.error));
  const budgets = await api.getBudgets();
  await api.shutdown();
  process.stdout.write(`\nsync id ${budgets.find((budget) => budget.state === "remote" && budget.hasKey).groupId}\n`);
})().catch((error) => { console.error(error); process.exit(1); });
"#;

pub struct ActualServer {
    pub address: String,
    name: String,
}

impl Drop for ActualServer {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", &format!("{}-bridge", self.name), &format!("{}-server", self.name)]).output();
        let _ = Command::new("docker").args(["network", "rm", &self.name]).output();
    }
}

fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap_or_else(|error| panic!("run docker: {error}"));

    assert!(output.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&output.stderr));

    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn published(container: &str, port: &str) -> String {
    let mapping = docker(&["port", container, port]);

    format!("http://{}", mapping.lines().next().unwrap())
}

async fn wait_for(http: &reqwest::Client, url: &str, what: &str) {
    let deadline = tokio::time::Instant::now() + STARTUP;

    while !http.get(url).header("x-api-key", API_KEY).send().await.is_ok_and(|response| response.status().is_success()) {
        assert!(tokio::time::Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

impl ActualServer {
    pub async fn start() -> ActualServer {
        let name = format!("mycelium-actual-{}", uuid::Uuid::new_v4().simple());
        let server_name = format!("{name}-server");
        let bridge_name = format!("{name}-bridge");
        let http = reqwest::Client::new();

        docker(&["network", "create", &name]);

        let mut actual = ActualServer { address: String::new(), name: name.clone() };

        docker(&["run", "-d", "--name", &server_name, "--network", &name, "-p", "127.0.0.1::5006", SERVER_IMAGE]);

        let server = published(&server_name, "5006");

        wait_for(&http, &format!("{server}/health"), "Actual server").await;

        let bootstrap = http.post(format!("{server}/account/bootstrap")).json(&json!({"password": SERVER_PASSWORD})).send().await.unwrap();

        assert!(bootstrap.status().is_success(), "bootstrap: {}", bootstrap.status());

        docker(&[
            "run", "-d", "--name", &bridge_name, "--network", &name, "-p", "127.0.0.1::5007",
            "-e", &format!("ACTUAL_SERVER_URL=http://{server_name}:5006/"),
            "-e", &format!("ACTUAL_SERVER_PASSWORD={SERVER_PASSWORD}"),
            "-e", &format!("API_KEY={API_KEY}"),
            BRIDGE_IMAGE,
        ]);
        actual.address = published(&bridge_name, "5007");
        wait_for(&http, &format!("{}/v1/actualhttpapiversion", actual.address), "Actual HTTP API").await;

        actual
    }

    pub async fn import(&self, budget: &Value) -> String {
        let response = reqwest::Client::new().post(format!("{}/v1/budgets/import?type=ynab5", self.address)).header("x-api-key", API_KEY).header("content-type", "application/octet-stream").body(budget.to_string()).send().await.unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();

        assert!(status.is_success(), "import: {body}");

        body["data"]["syncId"].as_str().unwrap().to_string()
    }

    pub fn encrypt(&self, sync_id: &str, password: &str) -> String {
        let output = docker(&["exec", "-w", "/usr/src/app", &format!("{}-bridge", self.name), "node", "-e", ENCRYPT, sync_id, password]);

        output.lines().find_map(|line| line.strip_prefix("sync id ")).unwrap_or_else(|| panic!("no sync id in {output}")).to_string()
    }
}
