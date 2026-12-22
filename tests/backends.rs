//! Real CLI, isolated homes, synthetic encrypted databases. No live WeChat data.
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    fs,
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    // Keep the writers open so the new row stays in WAL throughout the test.
    _writers: Vec<Connection>,
    home: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        // Unix socket names have a short length limit, notably on macOS.
        #[cfg(unix)]
        let home = tempfile::tempdir_in("/tmp").unwrap();
        #[cfg(not(unix))]
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".welink");
        let root = home.path().join("source");
        fs::create_dir(&dir).unwrap();
        let key = "42".repeat(32);
        let mut keys = json!({});
        let mut writers = vec![];
        let table = format!("Msg_{:x}", md5::compute("fixture_user"));
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 10;
        for (rel, setup, update) in [
            ("contact/contact.db", "CREATE TABLE contact(username TEXT,nick_name TEXT,remark TEXT,verify_flag INTEGER);
                INSERT INTO contact VALUES('fixture_user','PrivateNickname','',0);".to_owned(),String::new()),
            ("session/session.db",format!("CREATE TABLE SessionTable(username TEXT,unread_count INTEGER,summary TEXT,last_timestamp INTEGER,last_msg_type INTEGER,last_msg_sender TEXT,last_sender_display_name TEXT);
                INSERT INTO SessionTable VALUES('fixture_user',1,'initial',{ts}-1,1,'','');"),
                format!("UPDATE SessionTable SET last_timestamp={ts}, summary='wal_only'")),
            ("message/message_0.db",format!("CREATE TABLE Name2Id(user_name TEXT);
                INSERT INTO Name2Id VALUES('fixture_user');
                CREATE TABLE {table}(local_id INTEGER PRIMARY KEY,server_id INTEGER,sort_seq INTEGER,create_time INTEGER,local_type INTEGER,real_sender_id INTEGER,message_content TEXT,WCDB_CT_message_content INTEGER);
                INSERT INTO {table} VALUES(1,1,1,{ts}-1,1,1,'initial',0);"),
                format!("INSERT INTO {table} VALUES(2,2,2,{ts},1,1,'wal_only',0);"))
        ] {
            let path=root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let c=Connection::open(&path).unwrap();
            c.execute_batch(&format!("PRAGMA key=\"x'{key}'\"; PRAGMA journal_mode=WAL;
                PRAGMA wal_autocheckpoint=0; {setup} PRAGMA wal_checkpoint(TRUNCATE);")).unwrap();
            if !update.is_empty(){
                let before=fs::read(&path).unwrap();
                c.execute_batch(&update).unwrap();
                assert!(before==fs::read(&path).unwrap());
                assert!(fs::metadata(root.join(format!("{rel}-wal"))).unwrap().len()>32);
            }
            keys[rel]=json!(key);
            writers.push(c);
        }
        fs::write(dir.join("config.json"), json!({"db_dir":root}).to_string()).unwrap();
        fs::write(dir.join("all_keys.json"), keys.to_string()).unwrap();
        Self {
            _writers: writers,
            home,
        }
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_welink"));
        cmd.current_dir(self.home.path().join(".welink"))
            .env("HOME", self.home.path())
            .env_remove("SUDO_USER")
            .env_remove("WELINK_DAEMON_MODE")
            .env_remove("WELINK_BACKEND");
        cmd
    }

    fn query(&self, args: &[&str]) -> Value {
        parsed(self.cli().args(args).arg("--json").output().unwrap())
    }

    fn assert_no_cache(&self) {
        let path = self.home.path().join(".welink");
        assert_eq!(fs::read_dir(path).unwrap().count(), 2);
    }
}

fn parsed(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn direct_reads_committed_wal_and_preserves_pagination_and_privacy() {
    let f = Fixture::new();
    let s = f.query(&["sessions", "--backend", "direct", "--with-meta"]);
    assert_eq!(s["sessions"][0]["summary"], "wal_only");
    assert_eq!(s["meta"]["execution_backend"], "direct");
    assert!(s["meta"].get("daemon_probe").is_none());
    let first = f.query(&[
        "--backend",
        "direct",
        "history",
        "fixture_user",
        "-n",
        "1",
        "--with-meta",
    ]);
    assert_eq!(first["messages"][0]["content"], "wal_only");
    assert_eq!(
        first["messages"][0]["timestamp"],
        s["sessions"][0]["timestamp"]
    );
    assert_eq!(
        first["meta"]["cache_mode_per_shard"]["message/message_0.db"],
        "online"
    );
    let next = f.query(&[
        "--backend",
        "direct",
        "history",
        "fixture_user",
        "-n",
        "1",
        "--cursor",
        first["next_cursor"].as_str().unwrap(),
    ]);
    assert_eq!(next["messages"][0]["content"], "initial");
    let filtered = f.query(&[
        "--backend",
        "direct",
        "timeline",
        "--full",
        "--exclude-chat",
        "fixture_user",
    ]);
    assert_eq!(filtered["count"], 0);
    let result = f.query(&["--backend", "direct", "search", "wal_only"]);
    assert_eq!(result["results"][0]["content"], "wal_only");
    f.assert_no_cache();
}

#[test]
fn progress_stays_in_memory_or_uses_the_requested_path() {
    let f = Fixture::new();
    let state = f.home.path().join("private").join("cursor.json");
    let args = [
        "--backend",
        "direct",
        "new-messages",
        "--state-file",
        state.to_str().unwrap(),
        "--json",
    ];
    let batch = parsed(f.cli().args(args).arg("--no-save").output().unwrap());
    assert_eq!(batch["count"], 2);
    assert!(!state.exists());
    assert_eq!(parsed(f.cli().args(args).output().unwrap())["count"], 2);
    assert!(state.is_file());
    assert_eq!(parsed(f.cli().args(args).output().unwrap())["count"], 0);
    f.assert_no_cache();
}

#[cfg(unix)]
#[test]
fn auto_without_socket_is_read_only_and_diagnostics_are_redacted() {
    let f = Fixture::new();
    let data = f.query(&["sessions"]);
    assert_eq!(data["meta"]["execution_backend"], "direct");
    assert_eq!(data["meta"]["daemon_probe"]["connection_state"], "missing");
    let info = f.query(&["capabilities"]);
    assert_eq!(info["recommended_backend"], "direct");
    assert_eq!(info["capabilities"]["direct_query_verified"], true);
    assert_eq!(info["capabilities"]["known_message_shards"], 1);
    for secret in [
        "PrivateNickname",
        "fixture_user",
        "wal_only",
        "42424242",
        f.home.path().to_str().unwrap(),
    ] {
        assert!(!info.to_string().contains(secret));
    }
    f.assert_no_cache();
    fs::remove_file(f.home.path().join(".welink/all_keys.json")).unwrap();
    assert_eq!(
        f.query(&["capabilities"])["capabilities"]["failed_stage"],
        "keys_file"
    );
    assert!(!f.cli().arg("sessions").output().unwrap().status.success());
}

#[cfg(unix)]
fn fake_daemon(f: &Fixture, responses: Vec<(&'static str, &'static str)>) -> Output {
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixListener,
        time::{Duration, Instant},
    };
    let listener = UnixListener::bind(f.home.path().join(".welink/daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        for (cmd, response) in responses {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) => panic!("expected {cmd}: {e}"),
                }
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["cmd"], cmd);
            writeln!(stream, "{response}").unwrap();
        }
    });
    let output = f.cli().arg("sessions").output().unwrap();
    server.join().unwrap();
    assert!(!output.status.success());
    assert!(!f.home.path().join(".welink/daemon.pid").exists());
    output
}

#[cfg(unix)]
#[test]
fn malformed_ping_cannot_trigger_startup_or_fallback() {
    let output = fake_daemon(&Fixture::new(), vec![("ping", "not-json")]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("协议"));
}

#[cfg(unix)]
#[test]
fn application_errors_are_not_replayed_locally() {
    let output = fake_daemon(
        &Fixture::new(),
        vec![
            ("ping", r#"{"ok":true,"pong":true}"#),
            ("sessions", r#"{"ok":false,"error":"fixture denied"}"#),
        ],
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("fixture denied"));
}

#[test]
fn export_only_writes_selected_output() {
    let f = Fixture::new();
    let path = f.home.path().join("export.jsonl");
    let out = f
        .cli()
        .args([
            "--backend",
            "direct",
            "export",
            "fixture_user",
            "--all",
            "--format",
            "jsonl",
            "--fields",
            "content",
            "-o",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rows: Vec<Value> = fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        rows,
        vec![json!({"content":"initial"}), json!({"content":"wal_only"})]
    );
    f.assert_no_cache();
}

#[test]
fn failure_on_known_shard_never_writes_a_cache_or_returns_partial_success() {
    let f = Fixture::new();
    let config = f.home.path().join(".welink/all_keys.json");
    let mut keys: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    keys["message/message_1.db"] = json!("55".repeat(32));
    fs::write(config, keys.to_string()).unwrap();
    let out = f
        .cli()
        .args(["--backend", "direct", "timeline", "--full", "--json"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    f.assert_no_cache();
}

#[test]
fn watch_uses_a_workspace_checkpoint_and_observes_a_new_wal_commit() {
    use std::{process::Stdio, thread::sleep, time::Duration};
    let f = Fixture::new();
    let path = f.home.path().join("watch.json");
    let mut child = f
        .cli()
        .args([
            "--backend",
            "direct",
            "watch",
            "--interval-ms",
            "200",
            "--jsonl",
            "--state-file",
        ])
        .arg(&path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let current = || -> Option<i64> {
        let data: Value = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        data["sessions"]["fixture_user"].as_i64()
    };
    let mut initial = None;
    let mut observed = false;
    for _ in 0..240 {
        if let Some(ts) = current() {
            if initial.is_none() {
                initial = Some(ts);
                let table = format!("Msg_{:x}", md5::compute("fixture_user"));
                f._writers[2]
                    .execute_batch(&format!(
                        "INSERT INTO {table} VALUES(3,3,3,{ts}+1,1,1,'watch_wal',0)"
                    ))
                    .unwrap();
                f._writers[1]
                    .execute_batch("UPDATE SessionTable SET last_timestamp=last_timestamp+1")
                    .unwrap();
            } else if initial == Some(ts - 1) {
                observed = true;
                break;
            }
        }
        if child.try_wait().unwrap().is_some() {
            break;
        }
        sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let out = child.wait_with_output().unwrap();
    assert!(observed, "{}", String::from_utf8_lossy(&out.stderr));
    let event: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(event["content"], "watch_wal");
    f.assert_no_cache();
}

#[cfg(unix)]
#[test]
fn explicit_direct_skips_ipc_and_overrides_env() {
    use std::os::unix::net::UnixListener;
    let f = Fixture::new();
    let listener = UnixListener::bind(f.home.path().join(".welink/daemon.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    for (backend, args) in [
        ("daemon", vec!["--backend", "direct", "sessions", "--json"]),
        ("direct", vec!["sessions", "--json"]),
    ] {
        let out = parsed(
            f.cli()
                .env("WELINK_BACKEND", backend)
                .args(args)
                .output()
                .unwrap(),
        );
        assert_eq!(out["meta"]["execution_backend"], "direct");
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[cfg(unix)]
#[test]
fn local_daemon_and_direct_agree_on_wal_and_ids() {
    use std::{process::Stdio, time::Duration};
    struct Worker(std::process::Child);
    impl Drop for Worker {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let f = Fixture::new();
    let mut worker = Worker(
        f.cli()
            .env("WELINK_DAEMON_MODE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let socket = f.home.path().join(".welink/daemon.sock");
    for _ in 0..200 {
        if socket.exists() {
            break;
        }
        assert!(worker.0.try_wait().unwrap().is_none());
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(socket.exists());
    let daemon = f.query(&["history", "fixture_user", "--full"]);
    assert_eq!(daemon["meta"]["execution_backend"], "daemon");
    let direct = f.query(&["--backend", "direct", "history", "fixture_user", "--full"]);
    assert_eq!(direct["messages"], daemon["messages"]);
    assert_eq!(daemon["messages"][0]["content"], "wal_only");
    let sessions = f.query(&["--backend", "daemon", "sessions"]);
    assert_eq!(
        sessions["sessions"],
        f.query(&["--backend", "direct", "sessions"])["sessions"]
    );
}
