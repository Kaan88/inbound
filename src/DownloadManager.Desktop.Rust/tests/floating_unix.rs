#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

fn helper() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_inbound-desktop"));
    command.arg("--floating-progress");
    command
}

#[test]
fn exits_without_a_first_frame_even_without_a_display() {
    let output = helper()
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert!(output.stdout.is_empty());
}

#[test]
fn rejects_an_invalid_first_frame_without_emitting_a_gesture() {
    let mut child = helper()
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"{}\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing field"));
}

struct HelperChild(Child);

impl Drop for HelperChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires an X11 or macOS graphical session"]
fn native_first_frame_is_shown_then_eof_closes_window() {
    let mut child = HelperChild(
        helper()
            .env("INBOUND_FLOATING_REPORT_SHOWN", "1")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut input = child.0.stdin.take().unwrap();
    let output = child.0.stdout.take().unwrap();
    let (lines, received) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(output).lines() {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let frame = serde_json::json!({
        "view": {
            "title": "native-smoke.zip",
            "status": "Downloading",
            "rate": "1 MB/s",
            "eta": "00:10",
            "progress": 0.42,
            "command": "Pause",
            "pinned": true,
            "dark": false,
            "colors": [[250, 250, 250], [30, 30, 30], [206, 206, 206], [0, 94, 174]]
        },
        "visible": true,
        "revision": 42
    });
    writeln!(input, "{frame}").unwrap();
    let timeout = Duration::from_secs(15);
    let shown = received
        .recv_timeout(timeout)
        .expect("helper did not report a native visible window")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&shown).unwrap(),
        serde_json::json!({ "Shown": 42 })
    );

    drop(input);
    assert!(
        matches!(
            received.recv_timeout(timeout),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "helper did not close stdout after stdin EOF"
    );
    assert!(
        child.0.wait().unwrap().success(),
        "helper exited with an error"
    );
    reader.join().unwrap();
}
