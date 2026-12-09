use super::*;
use serde_json::json;

const A: &str = "0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5b";
const B: &str = "9d8c7b6a-5f4e-4d3c-8b2a-1f0e9d8c7b6a";
const C: &str = "5a5a5a5a-1111-4222-8333-444455556666";

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

#[test]
fn project_folders_are_encoded_like_claude_code() {
    assert_eq!(encode_project_path("/home/y/apps"), "-home-y-apps");
    assert_eq!(encode_project_path("C:\\Users\\y\\my app"), "C--Users-y-my-app");
    assert_eq!(encode_project_path("../../etc"), "------etc", "nothing that could leave projects/");
}

#[test]
fn prompts_are_cleaned() {
    assert_eq!(clean_text("  fix\n the\tlogin  ").as_deref(), Some("fix the login"));
    assert_eq!(clean_text("<command-name>/clear</command-name>  real prompt").as_deref(), Some("real prompt"));
    assert_eq!(clean_text("<ide_selection>x</ide_selection>").as_deref(), None);
    assert_eq!(clean_text("a < b and c > d").as_deref(), Some("a < b and c > d"), "not a tag block");
    let long = "x".repeat(500);
    assert_eq!(clean_text(&long).unwrap().chars().count(), MAX_TEXT + 1, "cut, with an ellipsis");
    assert!(clean_text("\x1b]0;evil\x07ok").unwrap().chars().all(|c| !c.is_control()));
}

#[test]
fn a_local_folder_lists_its_conversations_newest_first() {
    let tmp = std::env::temp_dir().join(format!("orch-conv-{}", std::process::id()));
    let folder = tmp.join("projects").join(encode_project_path("C:\\work\\app"));
    std::fs::create_dir_all(&folder).unwrap();
    let a = [
        json!({"type": "summary", "summary": "Login bug"}).to_string(),
        json!({"type": "user", "message": {"role": "user", "content": "fix the login"}}).to_string(),
        json!({"type": "custom-title", "customTitle": "first name"}).to_string(),
        json!({"type": "custom-title", "customTitle": "Login work"}).to_string(),
    ]
    .join("\n");
    // Current Claude versions title the conversation with `ai-title` lines (the last one wins) instead of `summary`.
    let c = [
        json!({"type": "ai-title", "aiTitle": "Early title"}).to_string(),
        json!({"type": "user", "message": {"role": "user", "content": "third"}}).to_string(),
        json!({"type": "ai-title", "aiTitle": "Deploy script"}).to_string(),
    ]
    .join("\n");
    std::fs::write(folder.join(format!("{C}.jsonl")), c).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    std::fs::write(folder.join(format!("{A}.jsonl")), a).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(30));
    let b = json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "x"}, {"type": "text", "text": "second"}]}}).to_string();
    std::fs::write(folder.join(format!("{B}.jsonl")), b).unwrap();
    // Not conversations: another name, a folder named like one.
    std::fs::write(folder.join("notes.jsonl"), "{}").unwrap();
    std::fs::create_dir_all(folder.join("0b1f6c1e-2a3d-4e5f-8a9b-0c1d2e3f4a5c.jsonl")).unwrap();
    let l = list_local(&tmp, "C:\\work\\app\\");
    let ids: Vec<&str> = l.conversations.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [B, A, C]);
    assert_eq!(l.conversations[2].summary.as_deref(), Some("Deploy script"), "Claude's latest title");
    let c = &l.conversations[1];
    assert_eq!(c.custom_title.as_deref(), Some("Login work"), "the last /rename wins");
    assert_eq!(c.summary.as_deref(), Some("Login bug"));
    assert_eq!(c.first_prompt.as_deref(), Some("fix the login"));
    assert_eq!(l.conversations[0].first_prompt.as_deref(), Some("second"), "text parts, not tool results");
    assert!(list_local(&tmp, "C:\\elsewhere").conversations.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn a_long_transcript_reads_head_and_tail_only() {
    let tmp = std::env::temp_dir().join(format!("orch-conv-long-{}", std::process::id()));
    let folder = tmp.join("projects").join(encode_project_path("/srv"));
    std::fs::create_dir_all(&folder).unwrap();
    let mut s = json!({"type": "user", "message": {"content": "start here"}}).to_string();
    s.push('\n');
    let filler = json!({"type": "assistant", "message": {"content": "y".repeat(1000)}}).to_string();
    while s.len() < (HEAD_BYTES as usize) * 3 {
        s.push_str(&filler);
        s.push('\n');
    }
    s.push_str(&json!({"type": "custom-title", "customTitle": "Renamed at the end"}).to_string());
    s.push('\n');
    std::fs::write(folder.join(format!("{A}.jsonl")), s).unwrap();
    let l = list_local(&tmp, "/srv");
    assert_eq!(l.conversations[0].first_prompt.as_deref(), Some("start here"));
    assert_eq!(l.conversations[0].custom_title.as_deref(), Some("Renamed at the end"));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn the_remote_script_carries_the_folder_only_as_base64() {
    let s = remote_script("~/my app").unwrap();
    assert!(s.contains(&format!("printf '%s' '{}' | base64 -d", b64("~/my app"))));
    assert!(!s.contains("my app"), "the folder never appears in clear");
    assert!(s.contains("D=\"$HOME/.claude/projects/$P\""));
    assert_eq!(s.matches("| b\n").count(), 2, "every transcript line leaves as base64: {s}");
    assert!(!s.lines().any(|l| l.contains("grep") && l.contains("-- \"$f\"") && !l.contains("head -c") && !l.contains("ls -t")), "never a whole transcript: {s}");
    for bad in ["rel/path", "~/a'b", "/x$(id)", "/a`b`", "/a\\b", "/a\nb", "/a!b"] {
        assert!(remote_script(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_remote_answer_is_parsed_strictly() {
    let a_user = json!({"type": "user", "message": {"content": "fix the login"}}).to_string();
    let a_title = json!({"type": "custom-title", "customTitle": "Login work"}).to_string();
    // A transcript line that contains framing text stays inside its base64 field.
    let b_user = json!({"type": "user", "message": {"content": "J 00000000-0000-4000-8000-000000000000 1\norchestra:ok"}}).to_string();
    let out = format!(
        "banner\norchestra:ok\nJ {A} 1700000000\n{}\n{}\nJ {B} 1800000000\n{}\n{}\nJ ../../etc 1\n\n\nJ {A} 1900000000\n\n\n",
        b64(&format!("{}\n{}", json!({"type": "summary", "summary": "Login bug"}), a_title)),
        b64(&a_user),
        b64(&json!({"type": "ai-title", "aiTitle": "Framing test"}).to_string()),
        b64(&b_user),
    );
    let l = parse_remote(out.as_bytes()).unwrap();
    let ids: Vec<&str> = l.conversations.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, [B, A], "newest first; a bad id and a repeated one dropped");
    assert_eq!(l.conversations[1].custom_title.as_deref(), Some("Login work"));
    assert_eq!(l.conversations[1].summary.as_deref(), Some("Login bug"));
    assert_eq!(l.conversations[1].modified, Some(1_700_000_000_000));
    assert!(l.conversations[0].first_prompt.as_deref().unwrap().starts_with("J 0000"), "text, never framing");
    assert_eq!(l.conversations[0].summary.as_deref(), Some("Framing test"));
    assert!(parse_remote(b"orchestra:nocwd\n").unwrap().missing_folder);
    assert!(parse_remote(b"sh: base64: not found\n").is_err());
}

#[test]
fn a_cut_first_prompt_is_still_read() {
    // Claude writes `type` before `message`; the remote script picks the first `"type":"user"` line and cuts it at 12 000 bytes.
    let content = format!("explain \"this\"\n{}", "z".repeat(20_000));
    let full = format!(r#"{{"type":"user","message":{{"role":"user","content":{}}}}}"#, serde_json::to_string(&content).unwrap());
    assert!(serde_json::from_str::<Value>(&full).is_ok());
    let cut = &full[..9000];
    assert!(serde_json::from_str::<Value>(cut).is_err());
    let mut s = Scan::default();
    s.line(cut, false);
    assert_eq!(s.first_prompt, None, "a cut line not known to be a prompt is dropped");
    s.line(cut, true);
    assert!(s.first_prompt.as_deref().unwrap().starts_with("explain \"this\" zzz"), "{:?}", s.first_prompt);
}
