//! Runs the real helper against a real app service, the way an MCP client does.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use auceps_core::{agent, service::Service};
use serde_json::{Value, json};

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u64,
}

impl Client {
    fn new(socket: &Path) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_auceps-mcp"))
            .env("AUCEPS_SOCKET", socket)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut c = Client {
            child,
            input,
            output: BufReader::new(output),
            id: 0,
        };
        c.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test-agent", "version": "1"}}),
        );
        writeln!(
            c.input,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .unwrap();
        c
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        writeln!(
            self.input,
            "{}",
            json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params})
        )
        .unwrap();
        loop {
            let mut line = String::new();
            assert!(
                self.output.read_line(&mut line).unwrap() > 0,
                "the helper quit"
            );
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == self.id {
                assert!(v["error"].is_null(), "{v}");
                return v["result"].clone();
            }
        }
    }
    /// The tool's answer, or the refusal as an error.
    fn tool(&mut self, name: &str, args: Value) -> Result<Value, String> {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        let text = r["content"][0]["text"].as_str().unwrap().to_string();
        if r["isError"] == true {
            Err(text)
        } else {
            Ok(serde_json::from_str(&text).unwrap())
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn an_agent_can_prepare_but_never_delete() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let home = dir.path().canonicalize().unwrap().join("me");
    let data = dir.path().join("data");
    let file = |rel: &str, bytes: usize| {
        let p = home.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![b'a'; bytes]).unwrap();
        p.to_str().unwrap().to_string()
    };
    let old = file("Projects/old/big.bin", 3 << 20);
    let key = file(".ssh/id_ed25519", 100);
    let readme = file("Projects/old/README.md", 20);
    let service = Service::new(home.to_str().unwrap(), &data, || {}).unwrap();

    // Closed app: a clear message instead of a crash.
    let socket = data.join(agent::SOCKET);
    let mut c = Client::new(&socket);
    assert!(
        c.tool("status", json!({}))
            .unwrap_err()
            .contains("isn't open")
    );

    agent::listen(service.clone()).unwrap();
    let tools = c.request("tools/list", json!({}));
    let names: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 12, "{names:?}");
    for t in tools["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
    }

    c.tool("start_scan", json!({"path": home})).unwrap();
    for _ in 0..1000 {
        let s = c.tool("status", json!({})).unwrap();
        if !s["scan"].is_null() && s["scanning"] == false && s["safety_check_running"] == false {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let largest = c.tool("largest_items", json!({})).unwrap();
    assert!(
        largest.as_array().unwrap().iter().any(|i| i["path"] == old),
        "{largest}"
    );
    assert_eq!(
        c.tool("read_excerpt", json!({"path": readme})).unwrap()["excerpt"],
        "a".repeat(20)
    );
    assert!(c.tool("read_excerpt", json!({"path": key})).is_err());

    let add = |path: &str| json!({"items": [{"path": path, "reason": "Old test data", "confidence": "high"}]});
    let r = c.tool("add_to_delete_area", add(&old)).unwrap();
    assert_eq!(r["added"][0], old.as_str(), "{r}");
    let r = c.tool("add_to_delete_area", add(&key)).unwrap();
    assert_eq!(r["refused"].as_array().unwrap().len(), 1, "{r}");
    let area = c.tool("list_delete_area", json!({})).unwrap();
    assert_eq!(area["items"][0]["added_by"], "test-agent");

    service
        .call("set_agent", json!({"enabled": false}))
        .unwrap();
    assert!(
        c.tool("list_delete_area", json!({}))
            .unwrap_err()
            .contains("turned off")
    );
    assert!(Path::new(&old).exists());
}
