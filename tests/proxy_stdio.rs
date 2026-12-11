use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

struct RunningProxy {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    config_path: std::path::PathBuf,
}

impl RunningProxy {
    fn start(allowed: &[&str], denied: &[&str], rate_limit_rpm: u32) -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after Unix epoch")
            .as_nanos();
        let config_path =
            std::env::temp_dir().join(format!("mcp-proxy-rs-{}-{unique}.toml", std::process::id()));
        let allowed = toml_array(allowed);
        let denied = toml_array(denied);
        let config = format!(
            "command = \"\"\nallowed_tools = {allowed}\ndenied_tools = {denied}\nrate_limit_rpm = {rate_limit_rpm}\ntimeout_ms = 5000\n"
        );
        std::fs::write(&config_path, config).expect("write test config");

        let mut command = Command::new(env!("CARGO_BIN_EXE_mcp-proxy-rs"));
        command
            .arg("run")
            .arg("--config")
            .arg(&config_path)
            .arg("--");
        configure_echo_child(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start proxy process");
        let stdin = child.stdin.take().expect("proxy stdin");
        let stdout = BufReader::new(child.stdout.take().expect("proxy stdout"));
        Self {
            child,
            stdin: Some(stdin),
            stdout,
            config_path,
        }
    }

    fn send_and_read(&mut self, line: &str) -> String {
        let stdin = self.stdin.as_mut().expect("proxy stdin is open");
        writeln!(stdin, "{line}").expect("write request");
        stdin.flush().expect("flush request");
        let mut response = String::new();
        self.stdout
            .read_line(&mut response)
            .expect("read proxy response");
        response
    }

    fn shutdown(mut self) {
        self.stdin.take();
        let status = self.child.wait().expect("wait for proxy");
        assert!(status.success(), "proxy exited with {status}");
        std::fs::remove_file(&self.config_path).expect("remove test config");
    }
}

impl Drop for RunningProxy {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.config_path);
    }
}

#[test]
fn forwards_jsonrpc_lines_unchanged_to_and_from_the_child() {
    let mut proxy = RunningProxy::start(&[], &[], 0);
    let request = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo","arguments":{"value":"hello"}}}"#;
    assert_eq!(proxy.send_and_read(request).trim(), request);
    proxy.shutdown();
}

#[test]
fn blocks_denied_tools_with_a_jsonrpc_error() {
    let mut proxy = RunningProxy::start(&[], &["secret"], 0);
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"secret"}}"#;
    let response: serde_json::Value =
        serde_json::from_str(&proxy.send_and_read(request)).expect("valid error response");
    assert_eq!(response["id"], 2);
    assert_eq!(response["error"]["code"], -32001);
    proxy.shutdown();
}

#[test]
fn rate_limiter_rejects_the_call_after_its_initial_token() {
    let mut proxy = RunningProxy::start(&[], &[], 1);
    let first = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo"}}"#;
    assert_eq!(proxy.send_and_read(first).trim(), first);
    let second = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"echo"}}"#;
    let response: serde_json::Value =
        serde_json::from_str(&proxy.send_and_read(second)).expect("valid error response");
    assert_eq!(response["id"], 4);
    assert_eq!(response["error"]["code"], -32002);
    proxy.shutdown();
}

fn toml_array(values: &[&str]) -> String {
    let serialized = values
        .iter()
        .map(|value| serde_json::to_string(value).expect("string serializes"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{serialized}]")
}

#[cfg(unix)]
fn configure_echo_child(command: &mut Command) {
    command
        .arg("sh")
        .arg("-c")
        .arg("while IFS= read -r line; do printf '%s\\n' \"$line\"; done");
}

#[cfg(windows)]
fn configure_echo_child(command: &mut Command) {
    command.arg("cmd.exe").arg("/C").arg("more");
}
