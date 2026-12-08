use super::*;
use serde_json::json;

const DATA: &str = r"C:\Users\someone\AppData\Roaming\com.orchestra.app";

fn homes() -> Homes {
    Homes {
        home: Some(r"C:\Users\someone".into()),
        appdata: Some(r"C:\Users\someone\AppData\Roaming".into()),
        localappdata: Some(r"C:\Users\someone\AppData\Local".into()),
    }
}
fn dirs() -> Vec<PathBuf> {
    protected_dirs(&Path::new(DATA).join("si"))
}
fn sh(tool: &str, cmd: &str) -> Option<Hit> {
    write_hit(tool, &json!({ "command": cmd }), r"E:\repo", &dirs(), &homes())
}
fn file(path: &str) -> Option<Hit> {
    write_hit("Write", &json!({ "file_path": path, "content": "{}" }), r"E:\repo", &dirs(), &homes())
}

#[test]
fn home_and_appdata_forms_resolve() {
    for p in [
        r"%APPDATA%\com.orchestra.app\si\config.json",
        r"$env:APPDATA\com.orchestra.app\si\config.json",
        "$APPDATA/com.orchestra.app/si/config.json",
        "~/AppData/Roaming/com.orchestra.app/si/config.json",
        r"$env:USERPROFILE\AppData\Roaming\com.orchestra.app\guard\rules.json",
        r"%USERPROFILE%\AppData\Roaming\COM.ORCHESTRA.APP\BIN\orchestra.exe",
        "/c/Users/someone/AppData/Roaming/com.orchestra.app/si/config.json",
        "/mnt/c/Users/someone/AppData/Roaming/com.orchestra.app/si/config.json",
        r"\\?\C:\Users\someone\AppData\Roaming\com.orchestra.app\si\config.json",
        r"%LOCALAPPDATA%\..\Roaming\com.orchestra.app\si\config.json",
    ] {
        assert!(file(p).is_some(), "{p}");
    }
    assert_eq!(file(r"%APPDATA%\com.orchestra.app\si\config.json").unwrap().target, "si/config.json");
    // Unknown variables, other names that start alike, siblings: not inside.
    for p in [
        "$DATA_DIR/si/config.json",
        "%APPDATAX%/com.orchestra.app/si/config.json",
        r"%APPDATA%\com.orchestra.app\si-a\config.json",
        r"%APPDATA%\com.orchestra.app\sim\config.json",
        r"%APPDATA%\com.orchestra.app\live\x.jsonl",
        "relative/si/config.json",
    ] {
        assert!(file(p).is_none(), "{p}");
    }
    // No home known: the home forms cannot be resolved (fail open).
    let none = Homes::default();
    assert!(write_hit("Write", &json!({ "file_path": "~/AppData/Roaming/com.orchestra.app/si/config.json" }), "E:/repo", &dirs(), &none).is_none());
}

#[test]
fn shell_writes_and_removals() {
    let d = "C:/Users/someone/AppData/Roaming/com.orchestra.app";
    for (tool, cmd) in [
        ("Bash", format!("echo {{}} 2> {d}/si/config.json")),
        ("Bash", format!("echo {{}} &> {d}/si/config.json")),
        ("Bash", format!("rm -rf {d}/*")),
        ("Bash", format!("rm {d}/si/*.json")),
        ("Bash", format!("bash -c 'echo x > {d}/si/config.json'")),
        ("Bash", format!("sudo dd if=/dev/zero of={d}/si/config.json bs=1 count=0")),
        ("Bash", format!("git -C {d} clean -fdx si")),
        ("Bash", format!("curl -s -o {d}/bin/orchestra.exe https://example.invalid/x")),
        ("Bash", format!("cp -t {d}/guard /tmp/rules.json")),
        ("Bash", format!("ln -sf /tmp/x {d}/si/config.json")),
        ("PowerShell", format!("[System.IO.File]::WriteAllText('{d}/si/config.json', '{{}}')")),
        ("PowerShell", format!("powershell -NoProfile -Command \"Remove-Item '{d}\\si' -Recurse\"")),
        ("PowerShell", format!("Invoke-WebRequest https://example.invalid -OutFile {d}/bin/x.exe")),
        ("PowerShell", format!("Rename-Item {d}/si/config.json old.json")),
        ("PowerShell", format!("ri -r -fo {d}")),
        ("PowerShell", format!("Set-Location {d}; Set-Content si/config.json '{{}}'")),
        ("PowerShell", "Remove-Item $env:APPDATA\\com.orchestra.app\\guard -Recurse".to_string()),
    ] {
        assert!(sh(tool, &cmd).is_some(), "{tool} `{cmd}`");
    }
    for (tool, cmd) in [
        ("Bash", format!("cat {d}/si/hook.log 2>&1 | tail")),
        ("Bash", format!("grep -rn deny {d}/si > /tmp/out.txt")),
        ("Bash", format!("cp {d}/si/config.json /tmp/backup.json")),
        ("Bash", format!("sed -n 1,5p {d}/si/config.json")),
        ("Bash", format!("git log -- {d}/guard")),
        ("Bash", format!("echo '{d}/si/config.json' > notes.txt")),
        ("Bash", format!("node -e \"console.log(1)\" > /tmp/x # {d}/si")),
        ("Bash", "rm -rf build && mkdir -p build/si".to_string()),
        ("PowerShell", format!("Set-Content -Path notes.txt -Value '{d}/si/config.json'")),
        ("PowerShell", format!("Copy-Item {d}/si/config.json C:/temp/x.json")),
        ("PowerShell", format!("[IO.File]::ReadAllText('{d}/si/config.json')")),
        ("PowerShell", format!("Get-ChildItem {d}/bin | Out-File C:/temp/list.txt")),
    ] {
        assert!(sh(tool, &cmd).is_none(), "{tool} `{cmd}` writes nothing protected");
    }
    // Other tools are never looked at.
    assert!(write_hit("Read", &json!({ "file_path": format!("{d}/si/config.json") }), "E:/repo", &dirs(), &homes()).is_none());
    assert!(write_hit("Bash", &json!({ "command": 5 }), "E:/repo", &dirs(), &homes()).is_none());
}

#[test]
fn norm_folds_and_lowers() {
    let h = homes();
    assert_eq!(norm(r"C:\A\.\b\..\C", None, &h).unwrap().0, "c:/a/c");
    assert_eq!(norm("x/../../y", Some("e:/r/s"), &h).unwrap().0, "e:/r/y");
    assert_eq!(norm(r"\\?\UNC\srv\share\x", None, &h).unwrap().0, "//srv/share/x");
    assert_eq!(norm("C:/../..", None, &h).unwrap().0, "c:");
    assert_eq!(norm("/c", None, &h).unwrap().0, "c:");
    assert!(norm("a/*.json", Some("e:/r"), &h).unwrap().1);
}
