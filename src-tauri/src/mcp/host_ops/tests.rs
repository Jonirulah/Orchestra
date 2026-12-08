//! host_ops through the MCP core with fake ssh, approver and SFTP: access levels, approval payloads, path guards,
//! transfers (result, background progress, cancel) and job tools (scripts sent, parsing, index, offsets).

use super::*;
use crate::mcp::{handle_rpc, Approver, AuditSink, CommandRunner, RunOutput, Snapshot, TermSource};
use sha2::Digest;
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct NoTerms;
impl TermSource for NoTerms {
    fn tail(&self, _: &str, _: usize) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Default)]
struct Audit(Mutex<Vec<AuditEntry>>);
impl AuditSink for Audit {
    fn record(&self, e: &AuditEntry) {
        self.0.lock().push(e.clone());
    }
}

/// Answers by script kind; records every script.
#[derive(Default)]
struct Runner {
    scripts: Mutex<Vec<String>>,
    replies: Mutex<Vec<Vec<u8>>>,
}
impl CommandRunner for Runner {
    fn run(&self, req: &RunRequest) -> RunOutput {
        self.scripts.lock().push(req.cmd.clone());
        let mut r = self.replies.lock();
        let out = if r.is_empty() { b"ok\n".to_vec() } else { r.remove(0) };
        RunOutput { stdout: out, exit_code: Some(0), ..Default::default() }
    }
}

struct Approve {
    answer: Decision,
    asked: Mutex<Vec<(String, Option<OpInfo>)>>,
}
impl Approver for Approve {
    fn ask(&self, r: &ApprovalRequest, _w: Duration) -> Decision {
        self.asked.lock().push((r.command.clone(), r.op.clone()));
        self.answer.clone()
    }
}

/// "Remote" = a local folder; slow mode sleeps per chunk so background progress can be observed.
struct FakeMover {
    remote_root: PathBuf,
    calls: AtomicUsize,
    slow: bool,
}
impl FakeMover {
    fn map(&self, remote: &str) -> PathBuf {
        self.remote_root.join(remote.trim_start_matches(['/', '~']).replace('/', "_"))
    }
}
impl Mover for FakeMover {
    fn probe(&self, _d: &crate::remote_metrics::Dest, remote: &str) -> Result<xfer::RemoteFile, String> {
        let p = self.map(remote);
        let md = std::fs::metadata(&p).ok();
        Ok(xfer::RemoteFile { path: remote.into(), exists: md.is_some(), is_dir: md.as_ref().is_some_and(|m| m.is_dir()), size: md.map(|m| m.len()) })
    }
    fn upload(&self, _d: &crate::remote_metrics::Dest, local: &Path, remote: &str, overwrite: bool, cancel: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<String, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let p = self.map(remote);
        if p.exists() && !overwrite {
            return Err(format!("E_EXISTS: {remote}"));
        }
        let data = std::fs::read(local).map_err(|e| e.to_string())?;
        for ch in data.chunks(64 * 1024) {
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::sftp::E_CANCEL.into());
            }
            if self.slow {
                std::thread::sleep(Duration::from_millis(40));
            }
            tick(ch.len() as u64);
        }
        std::fs::write(&p, &data).map_err(|e| e.to_string())?;
        Ok(xfer::hex(&sha2::Sha256::digest(&data)))
    }
    fn download(&self, _d: &crate::remote_metrics::Dest, remote: &str, tmp: &mut std::fs::File, _c: &AtomicBool, tick: &mut dyn FnMut(u64)) -> Result<u64, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let data = std::fs::read(self.map(remote)).map_err(|e| e.to_string())?;
        tmp.write_all(&data).map_err(|e| e.to_string())?;
        tick(data.len() as u64);
        Ok(data.len() as u64)
    }
}
use std::io::Write as _;

struct Fx {
    core: Arc<McpCore>,
    audit: Arc<Audit>,
    runner: Arc<Runner>,
    approver: Arc<Approve>,
    mover: Arc<FakeMover>,
    dir: PathBuf,
}

fn host(id: &str, access: &str) -> HostInfo {
    HostInfo { id: id.into(), name: format!("{id}-name"), host: format!("{id}.example.com"), user: Some("root".into()), port: Some(22), agent_access: access.into(), ..HostInfo::default() }
}

fn fx(tag: &str, decision: Decision, slow: bool) -> Fx {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("host-ops-tests").join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["mcp", "local", "remote"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let audit = Arc::new(Audit::default());
    let core = Arc::new(McpCore::new(Arc::new(NoTerms), audit.clone()));
    core.set_snapshot(Snapshot { hosts: vec![host("hfull", "full"), host("hask", "ask"), host("hread", "read"), host("hnone", "none")], panes: vec![] });
    let runner = Arc::new(Runner::default());
    let approver = Arc::new(Approve { answer: decision, asked: Mutex::new(vec![]) });
    core.set_exec(runner.clone(), approver.clone());
    let mover = Arc::new(FakeMover { remote_root: dir.join("remote"), calls: AtomicUsize::new(0), slow });
    core.ops.setup(Setup { mcp_dir: dir.join("mcp"), data_dir: Some(dir.join("mcp")), mover: mover.clone() });
    // Only `local` is an allowed root.
    let cfg = json!({"localRoots": [dir.join("local")], "jobsDir": "/srv/orchestra-jobs-test/jobs"});
    std::fs::write(dir.join("mcp").join("host-ops.json"), cfg.to_string()).unwrap();
    Fx { core, audit, runner, approver, mover, dir }
}

fn call(core: &McpCore, name: &str, args: Value) -> (bool, Value) {
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name": name, "arguments": args}}).to_string();
    let r: Value = serde_json::from_str(&handle_rpc(core, &body).unwrap()).unwrap();
    let res = &r["result"];
    let text = res["content"][0]["text"].as_str().unwrap_or("").to_string();
    (res["isError"].as_bool().unwrap(), serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn p(x: &Path) -> String {
    x.to_string_lossy().into_owned()
}

const ID: &str = "j-20251208-101112-cdef12";

fn state_reply(extra: &str) -> Vec<u8> {
    format!("ORCH_OK\nid={ID}\npid=4242\nalive=1\nstart=1765188672\nend=\nexit=\nstopped=\nsize=0\nname=build\nnow=1765188673\n{extra}").into_bytes()
}

#[test]
fn every_tool_rejects_read_and_none_hosts_without_connecting() {
    let f = fx("levels", Decision::Approved, false);
    std::fs::write(f.dir.join("local").join("a.bin"), b"abc").unwrap();
    for h in ["hread", "hnone", "nope"] {
        let cases = [
            ("upload_file", json!({"host": h, "local_path": p(&f.dir.join("local").join("a.bin")), "remote_path": "/srv/a.bin"})),
            ("download_file", json!({"host": h, "remote_path": "/srv/a.bin", "local_path": p(&f.dir.join("local").join("b.bin"))})),
            ("job_start", json!({"host": h, "cmd": "sleep 1"})),
            ("job_list", json!({"host": h})),
        ];
        for (tool, args) in cases {
            let (err, v) = call(&f.core, tool, args);
            assert!(err, "{tool} on {h} must fail: {v}");
            if h == "hread" {
                assert!(v.as_str().unwrap().contains("'read'"), "{v}");
            }
        }
    }
    assert!(f.runner.scripts.lock().is_empty());
    assert_eq!(f.mover.calls.load(Ordering::SeqCst), 0);
    assert!(f.approver.asked.lock().is_empty());
    let au = f.audit.0.lock();
    assert!(au.iter().all(|e| e.outcome == "denied"));
    assert!(au.iter().any(|e| e.tool == "upload_file" && e.mode.as_deref() == Some("read")));
}

#[test]
fn upload_at_ask_shows_both_paths_and_size_and_denial_does_nothing() {
    let f = fx("ask-deny", Decision::Denied, false);
    let src = f.dir.join("local").join("payload.bin");
    std::fs::write(&src, vec![7u8; 5000]).unwrap();
    let (err, v) = call(&f.core, "upload_file", json!({"host": "hask-name", "local_path": p(&src), "remote_path": "/srv/x/payload.bin", "overwrite": true}));
    assert!(err);
    assert!(v.as_str().unwrap().contains("denied by user"), "{v}");
    let asked = f.approver.asked.lock();
    let (text, op) = &asked[0];
    let op = op.clone().unwrap();
    assert_eq!(op.kind, "upload");
    assert_eq!(op.remote.as_deref(), Some("/srv/x/payload.bin"));
    assert!(op.local.as_deref().unwrap().to_lowercase().ends_with("local\\payload.bin"), "{op:?}");
    assert!(!op.local.as_deref().unwrap().starts_with(r"\\?\"), "shown without the \\\\?\\ prefix");
    assert_eq!(op.size, Some(5000));
    assert_eq!(op.overwrite, Some(true));
    assert!(text.contains("payload.bin") && text.contains("/srv/x/payload.bin") && text.contains("5000 bytes") && text.contains("replaces"), "{text}");
    assert_eq!(f.mover.calls.load(Ordering::SeqCst), 0, "nothing transferred after a denial");
    // The approval event the UI receives carries the op (camelCase, no nulls).
    let ev = serde_json::to_value(&op).unwrap();
    assert_eq!(ev, json!({"kind": "upload", "local": op.local, "remote": "/srv/x/payload.bin", "size": 5000, "overwrite": true}));
}

#[test]
fn upload_and_download_roundtrip_with_sha256_and_remote_verify() {
    let f = fx("roundtrip", Decision::Approved, false);
    let src = f.dir.join("local").join("data.bin");
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    std::fs::write(&src, &data).unwrap();
    let sha = xfer::hex(&sha2::Sha256::digest(&data));
    // The remote verify (sha256sum) answers with the right hash.
    f.runner.replies.lock().push(format!("{sha}  /srv/data.bin\n").into_bytes());
    let (err, v) = call(&f.core, "upload_file", json!({"host": "hask", "local_path": p(&src), "remote_path": "/srv/data.bin"}));
    assert!(!err, "{v}");
    assert_eq!(v["state"], "done");
    assert_eq!(v["bytes"], 300_000);
    assert_eq!(v["sha256"], sha);
    assert_eq!(v["sha256_match"], true);
    assert_eq!(f.runner.scripts.lock()[0], "sha256sum -- '/srv/data.bin'");
    assert_eq!(f.approver.asked.lock().len(), 1);
    // Same name again without overwrite: refused by the mover (exists).
    let (err, v) = call(&f.core, "upload_file", json!({"host": "hfull", "local_path": p(&src), "remote_path": "/srv/data.bin", "verify": false}));
    assert!(err, "{v}");
    assert!(v["error"].as_str().unwrap().contains("E_EXISTS"));
    // Download it back (full: no approval) to a new file.
    let back = f.dir.join("local").join("back.bin");
    f.runner.replies.lock().push(format!("{sha}  /srv/data.bin\n").into_bytes());
    let (err, v) = call(&f.core, "download_file", json!({"host": "hfull", "remote_path": "/srv/data.bin", "local_path": p(&back)}));
    assert!(!err, "{v}");
    assert_eq!(v["sha256"], sha);
    assert_eq!(v["sha256_match"], true);
    assert_eq!(std::fs::read(&back).unwrap(), data);
    assert!(!std::fs::read_dir(f.dir.join("local")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".orchestra-part")), "no temporary left");
    // Existing local target without overwrite: refused before connecting.
    let calls = f.mover.calls.load(Ordering::SeqCst);
    let (err, v) = call(&f.core, "download_file", json!({"host": "hfull", "remote_path": "/srv/data.bin", "local_path": p(&back)}));
    assert!(err && v.as_str().unwrap().contains("already exists"), "{v}");
    assert_eq!(f.mover.calls.load(Ordering::SeqCst), calls);
    // Mismatching remote hash is reported as an error.
    let back2 = f.dir.join("local").join("back2.bin");
    f.runner.replies.lock().push(b"0000000000000000000000000000000000000000000000000000000000000000  x\n".to_vec());
    let (err, v) = call(&f.core, "download_file", json!({"host": "hfull", "remote_path": "/srv/data.bin", "local_path": p(&back2)}));
    assert!(err, "{v}");
    assert_eq!(v["state"], "checksum_mismatch");
    // Audit: one "started" + one final record per transfer, with the sha.
    let au = f.audit.0.lock();
    assert!(au.iter().any(|e| e.tool == "upload_file" && e.output_head.as_deref() == Some(&format!("sha256={sha}")[..])));
    assert!(au.iter().any(|e| e.tool == "download_file" && e.bytes == 300_000 && e.decision.as_deref() == Some("auto")));
}

#[test]
fn local_guards_apply_through_the_tools() {
    let f = fx("guards", Decision::Approved, false);
    std::fs::create_dir_all(f.dir.join("outside")).unwrap();
    std::fs::write(f.dir.join("outside").join("o.bin"), b"o").unwrap();
    std::fs::create_dir_all(f.dir.join("local").join(".ssh")).unwrap();
    std::fs::write(f.dir.join("local").join(".ssh").join("id_rsa"), b"k").unwrap();
    std::fs::write(f.dir.join("remote").join("srv_r.bin"), b"r").unwrap();
    let cases = [
        ("upload_file", json!({"host": "hfull", "local_path": p(&f.dir.join("outside").join("o.bin")), "remote_path": "/srv/o"}), "outside"),
        ("upload_file", json!({"host": "hfull", "local_path": p(&f.dir.join("local").join(".ssh").join("id_rsa")), "remote_path": "/srv/k"}), "credentials"),
        ("upload_file", json!({"host": "hfull", "local_path": format!("{}\\..\\outside\\o.bin", p(&f.dir.join("local"))), "remote_path": "/srv/o"}), "'..'"),
        ("upload_file", json!({"host": "hfull", "local_path": "relative.bin", "remote_path": "/srv/o"}), "absolute"),
        ("upload_file", json!({"host": "hfull", "local_path": p(&f.dir.join("local").join("x")), "remote_path": "relative"}), "remote_path"),
        ("download_file", json!({"host": "hfull", "remote_path": "/srv/r.bin", "local_path": p(&f.dir.join("outside").join("n.bin"))}), "outside"),
        ("download_file", json!({"host": "hfull", "remote_path": "/srv/r.bin", "local_path": p(&f.dir.join("mcp").join("token"))}), "protected"),
    ];
    for (tool, args, why) in cases {
        let (err, v) = call(&f.core, tool, args.clone());
        assert!(err, "{tool} {args}");
        assert!(v.as_str().unwrap_or("").contains(why), "{tool} {args}: {v}");
    }
    assert_eq!(f.mover.calls.load(Ordering::SeqCst), 0);
    // Size cap from the config.
    std::fs::write(f.dir.join("mcp").join("host-ops.json"), json!({"localRoots": [f.dir.join("local")], "maxTransferBytes": 10}).to_string()).unwrap();
    std::fs::write(f.dir.join("local").join("big.bin"), vec![0u8; 11]).unwrap();
    let (err, v) = call(&f.core, "upload_file", json!({"host": "hfull", "local_path": p(&f.dir.join("local").join("big.bin")), "remote_path": "/srv/b"}));
    assert!(err && v.as_str().unwrap().contains("limit"), "{v}");
    // A broken config fails closed.
    std::fs::write(f.dir.join("mcp").join("host-ops.json"), "{\"localRoots\": 5}").unwrap();
    let (err, v) = call(&f.core, "upload_file", json!({"host": "hfull", "local_path": p(&f.dir.join("local").join("big.bin")), "remote_path": "/srv/b"}));
    assert!(err && v.as_str().unwrap().contains("host-ops.json"), "{v}");
}

#[test]
fn slow_transfer_returns_progress_then_status_and_cancel() {
    let f = fx("slow", Decision::Approved, true);
    let src = f.dir.join("local").join("slow.bin");
    std::fs::write(&src, vec![1u8; 64 * 1024 * 40]).unwrap(); // 40 chunks × 40 ms ≈ 1.6 s
    let (err, v) = call(&f.core, "upload_file", json!({"host": "hfull", "local_path": p(&src), "remote_path": "/srv/slow.bin", "wait_secs": 0, "verify": false}));
    assert!(!err, "{v}");
    assert_eq!(v["state"], "running");
    let id = v["transfer"].as_str().unwrap().to_string();
    assert_eq!(v["total"], 64 * 1024 * 40);
    let (_, v) = call(&f.core, "transfer_status", json!({"transfer": id, "wait_secs": 30}));
    assert_eq!(v["state"], "done", "{v}");
    assert_eq!(v["bytes"], 64 * 1024 * 40);
    // Cancel another one mid-way.
    let (_, v) = call(&f.core, "upload_file", json!({"host": "hfull", "local_path": p(&src), "remote_path": "/srv/slow2.bin", "wait_secs": 0, "verify": false}));
    let id = v["transfer"].as_str().unwrap().to_string();
    let (err, v) = call(&f.core, "transfer_status", json!({"transfer": id, "cancel": true}));
    assert!(err, "{v}");
    assert_eq!(v["state"], "cancelled");
    let (err, _) = call(&f.core, "transfer_status", json!({"transfer": "x-nope"}));
    assert!(err);
}

#[test]
fn job_start_sends_encoded_command_and_indexes_the_job() {
    let f = fx("jobstart", Decision::Approved, false);
    f.runner.replies.lock().push(state_reply(""));
    let cmd = "for i in $(seq 1 3); do echo \"line $i\"; sleep 1; done";
    let (err, v) = call(&f.core, "job_start", json!({"host": "hask", "cmd": cmd, "name": "build", "cwd": "/srv/orchestra-jobs-test"}));
    assert!(!err, "{v}");
    let job = v["job"].as_str().unwrap().to_string();
    assert!(jobs::valid_id(&job), "{job}");
    assert_eq!(v["state"], "running");
    assert_eq!(v["decision"], "approved");
    assert_eq!(v["log"], format!("/srv/orchestra-jobs-test/jobs/{job}/out.log"));
    // The user approved exactly the command.
    let asked = f.approver.asked.lock().clone();
    assert_eq!(asked[0].0, cmd);
    assert_eq!(asked[0].1.as_ref().unwrap().kind, "job_start");
    let script = f.runner.scripts.lock()[0].clone();
    assert!(script.starts_with(&format!("b='/srv/orchestra-jobs-test/jobs'\nd=\"$b\"/{job}\n")));
    assert!(script.contains(&jobs::b64(cmd.as_bytes())) && !script.contains("seq 1 3"));
    // Index: job_status finds the host by job id alone.
    f.runner.replies.lock().push(b"id=j-x\npid=4242\nalive=0\nstart=100\nend=160\nexit=0\nsize=21\nnow=200\n".to_vec());
    let (err, v) = call(&f.core, "job_status", json!({"job": job}));
    assert!(!err, "{v}");
    assert_eq!(v["state"], "exited");
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["elapsed_secs"], 60);
    assert_eq!(v["job"], job);
    let idx = jobs::load_index(&f.dir.join("mcp").join("jobs.json"));
    assert_eq!(idx.len(), 1);
    assert_eq!(idx[0].last_state.as_deref(), Some("exited"));
    assert_eq!(idx[0].jobs_dir, "/srv/orchestra-jobs-test/jobs");
    // Bad inputs never reach the host.
    let n = f.runner.scripts.lock().len();
    for bad in [json!({"host": "hfull", "cmd": ""}), json!({"host": "hfull", "cmd": "x", "name": "a;b"}), json!({"host": "hfull", "cmd": "x", "cwd": "rel"}), json!({"host": "hfull", "cmd": "a\u{1b}[2Jb"})] {
        assert!(call(&f.core, "job_start", bad).0);
    }
    for bad in [json!({"job": "../../etc"}), json!({"job": "j-20251208-101112-000000"}), json!({}), json!({"job": 5})] {
        assert!(call(&f.core, "job_status", bad.clone()).0, "{bad}");
        assert!(call(&f.core, "job_tail", bad.clone()).0, "{bad}");
        assert!(call(&f.core, "job_stop", bad).0);
    }
    assert_eq!(f.runner.scripts.lock().len(), n);
}

#[test]
fn job_start_error_and_denial() {
    let f = fx("joberr", Decision::Approved, false);
    f.runner.replies.lock().push(b"ORCH_ERR the working folder (cwd) does not exist on the host\n".to_vec());
    let (err, v) = call(&f.core, "job_start", json!({"host": "hfull", "cmd": "make", "cwd": "/nope"}));
    assert!(err && v.as_str().unwrap().contains("NOT started") && v.as_str().unwrap().contains("cwd"), "{v}");
    assert!(jobs::load_index(&f.dir.join("mcp").join("jobs.json")).is_empty());
    let f = fx("jobdeny", Decision::Expired, false);
    let (err, v) = call(&f.core, "job_start", json!({"host": "hask", "cmd": "make"}));
    assert!(err && v.as_str().unwrap().contains("NOTHING was done"), "{v}");
    assert!(f.runner.scripts.lock().is_empty());
    assert_eq!(f.audit.0.lock().last().unwrap().decision.as_deref(), Some("expired"));
}

fn start_one(f: &Fx) -> String {
    f.runner.replies.lock().push(state_reply(""));
    let (err, v) = call(&f.core, "job_start", json!({"host": "hfull", "cmd": "make"}));
    assert!(!err, "{v}");
    v["job"].as_str().unwrap().to_string()
}

#[test]
fn job_tail_offsets_are_incremental_and_utf8_safe() {
    let f = fx("jobtail", Decision::Approved, false);
    let job = start_one(&f);
    // First read from 0: "héllo\n" + first byte of "é" (C3) — the job is running, so the partial char is held back.
    let mut r = b"id=x\npid=1\nalive=1\nstart=1\nsize=9\nnow=2\nORCH_DATA\n".to_vec();
    r.extend_from_slice("héllo\n".as_bytes());
    r.push(0xC3);
    f.runner.replies.lock().push(r);
    let (err, v) = call(&f.core, "job_tail", json!({"job": job, "from_offset": 0}));
    assert!(!err, "{v}");
    assert_eq!(v["data"], "héllo\n");
    assert_eq!(v["from_offset"], 0);
    assert_eq!(v["next_offset"], 7);
    assert_eq!(v["eof"], false);
    assert!(f.runner.scripts.lock().last().unwrap().contains("tail -c +1 \"$d/out.log\" 2>/dev/null | head -c 60000"));
    // Next read starts at the held-back byte.
    f.runner.replies.lock().push([b"alive=0\nstart=1\nend=3\nexit=0\nsize=9\nnow=3\nORCH_DATA\n".to_vec(), "é".as_bytes().to_vec()].concat());
    let (_, v) = call(&f.core, "job_tail", json!({"job": job, "from_offset": 7, "bytes": 100}));
    assert!(f.runner.scripts.lock().last().unwrap().contains("tail -c +8 \"$d/out.log\" 2>/dev/null | head -c 100"));
    assert_eq!(v["data"], "é");
    assert_eq!(v["next_offset"], 9);
    assert_eq!(v["eof"], true);
    assert_eq!(v["state"], "exited");
    // Lines mode: next_offset is the snapshot size; ANSI codes are removed.
    f.runner.replies.lock().push(b"alive=1\nsize=50\nsnap=48\nORCH_DATA\n\x1b[31mred\x1b[0m\nlast\n".to_vec());
    let (_, v) = call(&f.core, "job_tail", json!({"job": job, "lines": 2}));
    assert_eq!(v["data"], "red\nlast\n");
    assert_eq!(v["next_offset"], 48);
    assert!(f.runner.scripts.lock().last().unwrap().contains("| tail -n 2 | tail -c 60000"));
    for bad in [json!({"job": job, "lines": 0}), json!({"job": job, "bytes": 60001}), json!({"job": job, "from_offset": -1})] {
        assert!(call(&f.core, "job_tail", bad).0);
    }
}

#[test]
fn job_stop_list_and_lost_folder() {
    let f = fx("jobstop", Decision::Approved, false);
    let job = start_one(&f);
    f.runner.replies.lock().push(format!("ORCH_STOPPED\nid={job}\npid=4242\nalive=0\nstart=100\nstopped=130\nsize=10\nnow=131\n").into_bytes());
    let (err, v) = call(&f.core, "job_stop", json!({"job": job}));
    assert!(!err, "{v}");
    assert_eq!(v["state"], "stopped");
    assert_eq!(v["result"], "stopped");
    assert!(f.runner.scripts.lock().last().unwrap().contains("kill -TERM -- \"-$p\""));
    // List from the host: a job started elsewhere is added to the index.
    let other = "j-20251207-090000-abcdef";
    f.runner.replies.lock().push(format!("id={job}\nalive=0\nstopped=130\nORCH_END\nid={other}\nalive=1\nstart=1765098000\nname=nightly\nORCH_END\nORCH_LIST_DONE\n").into_bytes());
    let (err, v) = call(&f.core, "job_list", json!({"host": "hfull"}));
    assert!(!err, "{v}");
    assert_eq!(v["jobs"].as_array().unwrap().len(), 2);
    assert_eq!(v["jobs"][1]["state"], "running");
    let (err, v) = call(&f.core, "job_list", json!({}));
    assert!(!err);
    let ids: Vec<&str> = v["jobs"].as_array().unwrap().iter().map(|j| j["job"].as_str().unwrap()).collect();
    assert!(ids.contains(&other) && ids.contains(&job.as_str()), "{v}");
    // The folder disappeared on the host.
    f.runner.replies.lock().push(b"ORCH_NOJOB\n".to_vec());
    let (err, v) = call(&f.core, "job_status", json!({"job": other}));
    assert!(err && v.as_str().unwrap().contains("no longer exists"), "{v}");
    // Lowering the host to read blocks reading its jobs too.
    let mut snap = f.core.snapshot.lock().clone();
    snap.hosts.iter_mut().find(|h| h.id == "hfull").unwrap().agent_access = "read".into();
    f.core.set_snapshot(snap);
    let n = f.runner.scripts.lock().len();
    assert!(call(&f.core, "job_tail", json!({"job": job})).0);
    assert_eq!(f.runner.scripts.lock().len(), n);
    let (_, v) = call(&f.core, "job_list", json!({}));
    assert!(!v["jobs"].as_array().unwrap().is_empty(), "hosts at read still show the local list");
}

#[test]
fn unavailable_without_setup() {
    let core = McpCore::new(Arc::new(NoTerms), Arc::new(Audit::default()));
    core.set_snapshot(Snapshot { hosts: vec![host("hfull", "full")], panes: vec![] });
    let (err, v) = call(&core, "job_list", json!({}));
    assert!(err && v.as_str().unwrap().contains("not available"));
}
