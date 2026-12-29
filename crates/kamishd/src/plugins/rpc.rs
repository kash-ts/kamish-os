use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use tokio::time::timeout;
use tracing::{debug, warn};

const RPC_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Serialize)]
struct RpcRequest<'a> {
    id: u64,
    method: &'a str,
    params: Value,
}

#[derive(Debug, Deserialize)]
struct RpcResponse {
    #[allow(dead_code)]
    id: u64,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<String>,
}

pub struct PluginProcess {
    plugin_id: String,
    child: Mutex<Option<Child>>,
    stdin: Mutex<ChildStdin>,
    stdout: Mutex<BufReader<ChildStdout>>,
    next_id: Mutex<u64>,
}

impl PluginProcess {
    /// Spawn a Rust plugin subprocess using a clean environment (`env_clear`) and safe `PATH`.
    /// Communication uses line-delimited JSON-RPC over stdin/stdout; logs go to stderr.
    pub async fn spawn(plugin_id: &str, binary_path: &Path) -> Result<Self, String> {
        let mut cmd = Command::new(binary_path);
        cmd.env_clear()
            .env("PATH", "/opt/kamish/bin:/usr/local/bin:/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Не удалось запустить плагин '{plugin_id}': {e}"))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("Плагин '{plugin_id}': stdin недоступен"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("Плагин '{plugin_id}': stdout недоступен"))?;

        if let Some(stderr) = child.stderr.take() {
            let pid = plugin_id.to_string();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!(plugin = %pid, "{line}");
                }
            });
        }

        Ok(Self {
            plugin_id: plugin_id.to_string(),
            child: Mutex::new(Some(child)),
            stdin: Mutex::new(stdin),
            stdout: Mutex::new(BufReader::new(stdout)),
            next_id: Mutex::new(1),
        })
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = {
            let mut n = self.next_id.lock().await;
            let curr = *n;
            *n += 1;
            curr
        };
        let req = RpcRequest { id, method, params };
        let mut encoded = serde_json::to_string(&req)
            .map_err(|e| format!("Ошибка сериализации RPC-запроса: {e}"))?;
        encoded.push('\n');

        let fut = async {
            {
                let mut stdin = self.stdin.lock().await;
                stdin
                    .write_all(encoded.as_bytes())
                    .await
                    .map_err(|e| format!("Ошибка записи в плагин '{}': {e}", self.plugin_id))?;
                stdin
                    .flush()
                    .await
                    .map_err(|e| format!("Ошибка flush в плагин '{}': {e}", self.plugin_id))?;
            }
            let mut line = String::new();
            let mut stdout = self.stdout.lock().await;
            let n = stdout
                .read_line(&mut line)
                .await
                .map_err(|e| format!("Ошибка чтения из плагина '{}': {e}", self.plugin_id))?;
            if n == 0 {
                return Err(format!("Плагин '{}' завершил работу", self.plugin_id));
            }
            let resp: RpcResponse = serde_json::from_str(&line)
                .map_err(|e| format!("Некорректный JSON-RPC ответ от '{}': {e}", self.plugin_id))?;
            if let Some(err) = resp.error {
                return Err(err);
            }
            Ok(resp.result.unwrap_or(Value::Null))
        };

        timeout(RPC_TIMEOUT, fut)
            .await
            .map_err(|_| format!("Таймаут вызова '{method}' плагина '{}'", self.plugin_id))?
    }

    pub async fn shutdown(&self) {
        let _ = self.call("shutdown", json!({})).await;
        let mut guard = self.child.lock().await;
        if let Some(mut child) = guard.take() {
            if let Err(err) = child.kill().await {
                warn!(plugin = %self.plugin_id, %err, "Failed to terminate plugin process");
            }
        }
    }
}
