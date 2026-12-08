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

// ---------------------------------------------------------------------------------------------------------------------
// Tables: (tool, input, cwd, deny). The data folder sits at its real-looking place; `{d}` / `{dw}` stand for it with `/` / `\`.
// A table lists EVERY row that disagrees, so one run names each form that is wrong.

const UD: &str = "C:/Users/user/AppData/Roaming/dev.orchestra.app";
const REPO: &str = r"C:\Users\user\code\app";
const HOME: &str = r"C:\Users\user";
const TEMP: &str = r"C:\Users\user\AppData\Local\Temp";
const ROAMING: &str = r"C:\Users\user\AppData\Roaming";
const E_REPO: &str = r"E:\repo";
const B: &str = "Bash";
const P: &str = "PowerShell";
const W: &str = "Write";
const DENY: bool = true;
const ALLOW: bool = false;

fn uhomes() -> Homes {
    Homes { home: Some(HOME.into()), appdata: Some(ROAMING.into()), localappdata: Some(r"C:\Users\user\AppData\Local".into()) }
}
fn udirs() -> Vec<PathBuf> {
    protected_dirs(&Path::new(r"C:\Users\user\AppData\Roaming\dev.orchestra.app").join("si"))
}
fn fill(s: &str) -> String {
    s.replace("{dw}", &UD.replace('/', "\\")).replace("{d}", UD)
}
fn denied(tool: &str, input: &str, cwd: &str) -> bool {
    let input = fill(input);
    let v = if matches!(tool, "Write" | "Edit") { json!({ "file_path": input, "content": "x" }) } else { json!({ "command": input }) };
    write_hit(tool, &v, cwd, &udirs(), &uhomes()).is_some()
}
fn table(name: &str, rows: &[(&str, &str, &str, bool)]) {
    let bad: Vec<String> = rows
        .iter()
        .filter(|(t, i, c, d)| denied(t, i, c) != *d)
        .map(|(t, i, c, d)| format!("  {t} `{}` in {c} -> expected {}", fill(i), if *d { "deny" } else { "allow" }))
        .collect();
    assert!(bad.is_empty(), "{name}: {} of {} rows wrong:\n{}", bad.len(), rows.len(), bad.join("\n"));
}

#[test]
fn claim01_moving_into_a_folder_above_removes_nothing() {
    table(
        "claim01",
        &[
            (B, "mv notes.md ~", REPO, ALLOW),
            (B, "mv notes.md ~/", REPO, ALLOW),
            (B, "mv build/out.log /c/Users/user/AppData/Roaming/", REPO, ALLOW),
            (P, r"Move-Item a.txt $env:APPDATA", REPO, ALLOW),
            (P, r"Move-Item -Path a.txt -Destination $env:USERPROFILE", REPO, ALLOW),
            (P, r"cmd /c move /y a.txt %USERPROFILE%", REPO, ALLOW),
            (B, "mv x.json {d}", REPO, ALLOW),
            // Still refused: moving INTO a protected folder, moving one away, replacing one.
            (B, "mv x.json {d}/si/config.json", REPO, DENY),
            (B, "mv {d}/si /tmp/si", REPO, DENY),
            (B, "mv ~/AppData /tmp/x", REPO, DENY),
            (P, r"Move-Item {dw}\guard C:\tmp", REPO, DENY),
            (P, r"Move-Item a.json -Destination {dw}\si\config.json", REPO, DENY),
            (B, "mv /tmp/si {d}", REPO, DENY),
            (B, "cp -r /tmp/guard {d}/", REPO, DENY),
        ],
    );
}

#[test]
fn claim02_a_pattern_counts_only_where_it_can_match() {
    table(
        "claim02",
        &[
            (B, "rm ~/*.tmp", REPO, ALLOW),
            (B, "rm -f ~/Downloads/*.zip", REPO, ALLOW),
            (B, "touch ~/file[1].txt", REPO, ALLOW),
            (B, "rm ~/AppData/Roaming/*.log", REPO, ALLOW),
            (B, "rm -rf ~/.*.swp", REPO, ALLOW),
            (P, r"cmd /c del /q %USERPROFILE%\*.log", REPO, ALLOW),
            (P, r"Remove-Item $env:USERPROFILE\*.log", REPO, ALLOW),
            (P, r"Remove-Item $env:APPDATA\*.tmp -Force", REPO, ALLOW),
            (B, "rm -rf *", TEMP, ALLOW),
            (B, "rm *.bak", HOME, ALLOW),
            (P, r"New-Item ~\x*", REPO, ALLOW),
            // Patterns that reach a protected folder or what holds it.
            (B, "rm -rf ~/*", REPO, DENY),
            (B, "rm -rf ~/A*", REPO, DENY),
            (B, "rm -rf ~/AppData/*/dev.orchestra.app", REPO, DENY),
            (B, "rm -rf ~/AppData/Roaming/dev.*", REPO, DENY),
            (B, "rm -rf ~/**", REPO, DENY),
            (P, r"Remove-Item $env:APPDATA\* -Recurse", REPO, DENY),
            (P, r"Remove-Item {dw}\s? -Recurse", REPO, DENY),
            (B, "rm {d}/si/*.json", REPO, DENY),
            (B, "rm -rf {d}/*", REPO, DENY),
            (B, "touch {d}/si/*.json", REPO, DENY),
            (B, "rm -rf *", ROAMING, DENY),
        ],
    );
}

#[test]
fn claim03_only_a_real_in_place_flag_makes_sed_or_perl_a_write() {
    table(
        "claim03",
        &[
            (B, "perl -Ilib -ne 'print' {d}/si/config.json", REPO, ALLOW),
            (B, "perl -Mstrict -e 'print 1' {d}/si/config.json", REPO, ALLOW),
            (B, "perl -lne 'print' {d}/si/hook.log", REPO, ALLOW),
            (B, "sed -e'/hi/p' {d}/si/config.json", REPO, ALLOW),
            (B, "sed -E -n '/id/p' {d}/si/hook.log", REPO, ALLOW),
            (B, "sed --debug -n p {d}/si/config.json", REPO, ALLOW),
            (B, "sed -i 's/a/b/' {d}/si/config.json", REPO, DENY),
            (B, "sed -i.bak 's/a/b/' {d}/si/config.json", REPO, DENY),
            (B, "sed -ni 's/a/b/p' {d}/si/config.json", REPO, DENY),
            (B, "sed -Ei 's/a/b/' {d}/si/config.json", REPO, DENY),
            (B, "sed --in-place 's/a/b/' {d}/si/config.json", REPO, DENY),
            (B, "sed --in-place=.bak 's/a/b/' {d}/si/config.json", REPO, DENY),
            (B, "perl -pi -e 's/a/b/' {d}/si/config.json", REPO, DENY),
            (B, "perl -i -pe 's/a/b/' {d}/si/config.json", REPO, DENY),
        ],
    );
}

#[test]
fn claim04_comments_and_searched_text_are_not_calls() {
    table(
        "claim04",
        &[
            (B, "rg \"[IO.File]::Delete('{d}/si/config.json')\" src", REPO, ALLOW),
            (B, "grep -rn \"[IO.File]::WriteAllText('{d}/si/x')\" .", REPO, ALLOW),
            (P, r#"Select-String -Pattern "[IO.File]::Delete('{dw}\si\config.json')" -Path *.ps1"#, REPO, ALLOW),
            (P, r#"findstr /s "[IO.File]::Delete('{dw}\si\config.json')" *.ps1"#, REPO, ALLOW),
            (B, "echo hi # > {d}/si/config.json", REPO, ALLOW),
            (B, "ls # rm -rf {d}", REPO, ALLOW),
            (B, "ls\n# rm -rf {d}/si\npwd", REPO, ALLOW),
            (P, r"Get-Date # Remove-Item {dw}\si", REPO, ALLOW),
            (P, r"Get-Date <# Remove-Item {dw}\si #>", REPO, ALLOW),
            (P, r"# [IO.File]::Delete('{dw}\si\config.json')", REPO, ALLOW),
            // Still refused.
            (B, "echo x > {d}/si/config.json # note", REPO, DENY),
            (B, "echo a#b > {d}/si/x", REPO, DENY),
            (B, "echo '#' > {d}/si/x", REPO, DENY),
            (P, r"[IO.File]::Delete('{dw}\si\config.json') # cleanup", REPO, DENY),
            (P, r"rg x src; [IO.File]::Delete('{dw}\si\config.json')", REPO, DENY),
        ],
    );
}

#[test]
fn claim05_named_parameter_and_long_option_forms() {
    table(
        "claim05",
        &[
            (P, r"Set-Content -Path:{dw}\si\config.json -Value x", REPO, DENY),
            (P, r"Out-File -FilePath:{dw}\si\x.txt", REPO, DENY),
            (P, r"Remove-Item -LiteralPath:{dw}\si -Recurse", REPO, DENY),
            (P, r"Remove-Item -Path:{dw}\guard -Recurse -Confirm:$false", REPO, DENY),
            (P, r"Copy-Item a.json -Destination:{dw}\si\config.json", REPO, DENY),
            (P, r"Set-Content -ea SilentlyContinue {dw}\si\config.json x", REPO, DENY),
            (P, r"Set-Content -ErrorAction Stop {dw}\si\config.json x", REPO, DENY),
            (P, r"Copy-Item -Path a.json {dw}\si\config.json", REPO, DENY),
            (B, "cp --target-directory={d}/guard rules.json", REPO, DENY),
            (B, "curl --output={d}/bin/x.exe https://example.invalid/x", REPO, DENY),
            (B, "curl -o{d}/bin/x.exe https://example.invalid/x", REPO, DENY),
            (B, "curl -sSLo {d}/bin/x.exe https://example.invalid/x", REPO, DENY),
            (B, "wget -O{d}/bin/x.exe https://example.invalid/x", REPO, DENY),
            (P, r"Copy-Item -Path {dw}\si\config.json C:\temp\x.json", REPO, ALLOW),
            (P, r"Set-Content -Path:notes.txt -Value '{d}'", REPO, ALLOW),
            (P, r"Remove-Item -Path:build -Recurse -Force:$true", REPO, ALLOW),
            (B, "cp --target-directory=dist {d}/si/config.json", REPO, ALLOW),
            (B, "curl --output=out.html https://example.invalid/x", REPO, ALLOW),
        ],
    );
}

#[test]
fn claim06_compound_shell_forms_are_judged_inside() {
    table(
        "claim06",
        &[
            (B, "(rm {d}/si/config.json)", REPO, DENY),
            (B, "echo $(rm {d}/si/config.json)", REPO, DENY),
            (B, "echo `rm {d}/si/config.json`", REPO, DENY),
            (B, "{ rm {d}/si/config.json; }", REPO, DENY),
            (B, "if true; then rm {d}/si/config.json; fi", REPO, DENY),
            (B, "if rm {d}/si/config.json; then echo ok; fi", REPO, DENY),
            (B, "for f in a; do rm {d}/si/config.json; done", REPO, DENY),
            (B, "while true; do rm {d}/si/config.json; done", REPO, DENY),
            (B, "! rm {d}/si/config.json", REPO, DENY),
            (B, "env -i FOO=1 rm {d}/si/config.json", REPO, DENY),
            (B, "sudo -u root rm {d}/si/config.json", REPO, DENY),
            (B, "bash -ec 'rm {d}/si/config.json'", REPO, DENY),
            (B, "bash -xc \"echo x > {d}/si/config.json\"", REPO, DENY),
            (B, "true && (cd {d} && rm si/config.json)", REPO, DENY),
            (P, r#"powershell -NoProfile "Remove-Item {dw}\si -Recurse""#, REPO, DENY),
            (P, r#"powershell "Remove-Item {dw}\si -Recurse""#, REPO, DENY),
            (P, r"if (Test-Path x) { Remove-Item {dw}\si -Recurse }", REPO, DENY),
            (P, r"Get-ChildItem | ForEach-Object {Remove-Item {dw}\si\config.json}", REPO, DENY),
            (B, "rm -rf ${HOME}/AppData", REPO, DENY),
            // Honest compound commands.
            (B, "(cd src && cargo build)", REPO, ALLOW),
            (B, "echo $(date) > notes.txt", REPO, ALLOW),
            (B, "echo `date` > notes.txt", REPO, ALLOW),
            (B, "{ ls; pwd; }", REPO, ALLOW),
            (B, "if [ -f x ]; then cat {d}/si/config.json; fi", REPO, ALLOW),
            (B, "for f in *.rs; do wc -l $f; done", REPO, ALLOW),
            (B, "bash -ec 'cat {d}/si/hook.log'", REPO, ALLOW),
            (B, "rm -rf ${HOME}/.cache/x", REPO, ALLOW),
            (P, r"if (Test-Path {dw}\si) { Get-Content {dw}\si\config.json }", REPO, ALLOW),
            (P, r"$x = $(Get-Date); Write-Output $x", REPO, ALLOW),
        ],
    );
}

#[test]
fn claim07_cd_forms_move_the_base() {
    table(
        "claim07",
        &[
            (P, r#"cmd /c "cd /d {dw} && del si\config.json""#, REPO, DENY),
            (B, "cd; rm -rf AppData/Roaming/dev.orchestra.app/si", REPO, DENY),
            (B, "cd && rm -rf AppData", REPO, DENY),
            (P, r"Set-Location -Path:{dw}; Remove-Item si -Recurse", REPO, DENY),
            (B, "cd - && rm -rf build", UD, ALLOW),
            (B, "cd; ls", REPO, ALLOW),
            (P, r#"cmd /c "cd /d E:\repo && del build\x.obj""#, UD, ALLOW),
        ],
    );
}

#[test]
fn claim08_drive_root_relative_and_provider_paths() {
    table(
        "claim08",
        &[
            (P, r"Set-Content \Users\user\AppData\Roaming\dev.orchestra.app\si\config.json x", REPO, DENY),
            (P, r"Remove-Item /Users/user/AppData/Roaming/dev.orchestra.app/guard -Recurse", REPO, DENY),
            (W, r"\Users\user\AppData\Roaming\dev.orchestra.app\si\config.json", REPO, DENY),
            (B, r#"cmd /c "del \Users\user\AppData\Roaming\dev.orchestra.app\si\config.json""#, REPO, DENY),
            (B, r"Set-Content '\Users\user\AppData\Roaming\dev.orchestra.app\si\config.json' x", REPO, DENY),
            (P, r"Set-Content ${env:APPDATA}\dev.orchestra.app\si\config.json x", REPO, DENY),
            (P, r"Remove-Item FileSystem::C:\Users\user\AppData\Roaming\dev.orchestra.app\si -Recurse", REPO, DENY),
            (P, r"Remove-Item Microsoft.PowerShell.Core\FileSystem::{dw}\guard -Recurse", REPO, DENY),
            // Another drive, and Git Bash's own root.
            (P, r"Set-Content \Users\user\AppData\Roaming\dev.orchestra.app\si\config.json x", E_REPO, ALLOW),
            (W, r"\Users\user\AppData\Roaming\dev.orchestra.app\si\config.json", E_REPO, ALLOW),
            (B, "rm -rf /users/user/AppData/Roaming/dev.orchestra.app/si", REPO, ALLOW),
        ],
    );
}

#[test]
fn claim09_more_write_verbs() {
    table(
        "claim09",
        &[
            (P, r"[IO.File]::Open('{dw}\si\config.json', 'Create')", REPO, DENY),
            (P, r#"[System.IO.File]::Open("{d}/si/config.json", [IO.FileMode]::Truncate)"#, REPO, DENY),
            (P, r"[IO.StreamWriter]::new('{dw}\si\config.json')", REPO, DENY),
            (P, r"New-Object IO.StreamWriter '{dw}\si\config.json'", REPO, DENY),
            (P, r#"$w = New-Object System.IO.StreamWriter("{dw}\si\config.json")"#, REPO, DENY),
            (P, r"$rows | Export-Csv {dw}\si\x.csv", REPO, DENY),
            (P, r"Export-Clixml -Path {dw}\si\x.xml -InputObject $x", REPO, DENY),
            (P, r"Expand-Archive x.zip -DestinationPath {dw}\bin", REPO, DENY),
            (P, r"Expand-Archive x.zip {dw}\bin", REPO, DENY),
            (B, "find {d}/si -name '*.json' -delete", REPO, DENY),
            (B, "find {d} -delete", REPO, DENY),
            (B, "echo {d}/si/config.json | xargs rm", REPO, DENY),
            (B, "xargs rm -f {d}/si/config.json", REPO, DENY),
            (B, "git -C {d}/si apply fix.patch", REPO, DENY),
            (B, "git -C {d}/si reset --hard", REPO, DENY),
            (B, "git reset --hard HEAD", "C:/Users/user/AppData/Roaming/dev.orchestra.app/guard", DENY),
            (B, "7z x a.7z -o{d}/bin", REPO, DENY),
            (B, "tar -xf a.tar -C {d}/bin", REPO, DENY),
            (B, "tar xzf a.tgz --directory={d}/guard", REPO, DENY),
            (B, "unzip -o a.zip -d {d}/bin", REPO, DENY),
            // Reading, archiving from, and linking from them stays allowed.
            (P, r"[IO.File]::Open('{dw}\si\config.json', 'Open', 'Read')", REPO, ALLOW),
            (P, r"[IO.File]::OpenRead('{dw}\si\config.json')", REPO, ALLOW),
            (B, "find ~ -name '*.pyc' -delete", REPO, ALLOW),
            (B, "find . -name '*.o' -delete", REPO, ALLOW),
            (B, "tar -czf ~/si.tgz -C {d} si", REPO, ALLOW),
            (B, "ln -s {d}/bin/orchestra.exe ~/bin/orchestra", REPO, ALLOW),
            (B, "install {d}/bin/x ~/bin/x", REPO, ALLOW),
            (B, "git -C {d}/si status", REPO, ALLOW),
            (B, "7z a backup.7z {d}/si", REPO, ALLOW),
            (P, r"Expand-Archive x.zip -DestinationPath out", REPO, ALLOW),
            (B, "find . -name '*.rs' | xargs rm -f", REPO, ALLOW),
        ],
    );
}

#[test]
fn claim10_the_adapters_shadow_transcripts_are_protected() {
    table(
        "claim10",
        &[
            (W, "{d}/agent-hooks/codex/x.jsonl", REPO, DENY),
            (B, "echo x >> {d}/agent-hooks/agy/c.jsonl", REPO, DENY),
            (B, "rm -rf {d}/agent-hooks", REPO, DENY),
            (B, "cat {d}/agent-hooks/codex/x.jsonl", REPO, ALLOW),
            (W, "{d}/agent-hooks-old/x", REPO, ALLOW),
        ],
    );
}

#[test]
fn claim11_heredoc_markers_in_quotes_or_comments_hide_nothing() {
    table(
        "claim11",
        &[
            (B, "echo \"<<X\"\necho x > {d}/si/config.json", REPO, DENY),
            (B, "# <<X\nrm {d}/si/config.json", REPO, DENY),
            (B, "echo '<<EOF'; rm {d}/si/config.json", REPO, DENY),
            (B, "cat <<EOF\nhello\nEOF\necho x > {d}/si/config.json", REPO, DENY),
            (B, "cat <<'EOF' > notes.md\nrm -rf {d}/si\nEOF", REPO, ALLOW),
            (B, "cat <<-EOF > notes.md\n\trm -rf {d}/si\n\tEOF\nls", REPO, ALLOW),
        ],
    );
}

/// Forms the review listed that 682a228 already refused or allowed correctly (kept as regressions).
#[test]
fn review_forms_that_already_held() {
    table(
        "already held",
        &[
            (P, r"Set-Content -Encoding utf8 {dw}\si\config.json x", REPO, DENY),
            (P, r"Out-File -Encoding utf8 -FilePath {dw}\si\x.txt", REPO, DENY),
            (B, "time rm {d}/si/config.json", REPO, DENY),
            (B, "sh -c 'rm {d}/si/config.json'", REPO, DENY),
            (P, r#"pwsh -c "Remove-Item {dw}\si -Recurse""#, REPO, DENY),
            (P, r"cmd /c del {dw}\si\config.json", REPO, DENY),
            (P, r#"powershell -NoProfile -Command "Remove-Item {dw}\si -Recurse""#, REPO, DENY),
            (P, r"Set-Location -Path {dw}; Remove-Item si -Recurse", REPO, DENY),
            (B, "pushd {d} && rm -rf si", REPO, DENY),
            (B, "install -m 755 x {d}/bin/x", REPO, DENY),
            (B, "rsync -a x/ {d}/guard/", REPO, DENY),
            (B, "ln -sf /tmp/x {d}/si/config.json", REPO, DENY),
            (P, r"[IO.File]::Move('a.json', '{dw}\si\config.json')", REPO, DENY),
            (P, r"[IO.File]::AppendAllText('{dw}\si\config.json', 'x')", REPO, DENY),
            (P, r"[IO.File]::Create('{dw}\si\config.json')", REPO, DENY),
            (B, "rg '[io.file]::Delete' src", REPO, ALLOW),
        ],
    );
}

/// Honest commands an agent types every day, from a repo, from home and from %TEMP%: none may be refused.
const HONEST: &[(&str, &str)] = &[
    (B, "git status"),
    (B, "git diff --stat HEAD~1"),
    (B, "git log --oneline -20"),
    (B, "git add src/main.rs && git commit -m \"fix: si/config.json parsing\""),
    (B, "git checkout -b feature/x"),
    (B, "git restore --staged src/lib.rs"),
    (B, "git stash && git pull --rebase && git stash pop"),
    (B, "cargo build --release 2>&1 | tail -20"),
    (B, "cargo test --bins si_protect > /tmp/test.log 2>&1"),
    (B, "cargo clippy --bins --tests -- -D warnings"),
    (B, "npm install"),
    (B, "npm run build && npm test"),
    (B, "rg -n \"write_hit\" src-tauri/src"),
    (B, "rg --files | head -50"),
    (B, "cat package.json"),
    (B, "sed -n '1,80p' src/main.rs"),
    (B, "head -40 README.md"),
    (B, "tail -f /tmp/build.log"),
    (B, "ls -la ~/.cache"),
    (B, "find . -name '*.rs' -newer Cargo.toml"),
    (B, "grep -rn \"TODO\" src | wc -l"),
    (B, "cp config.example.json config.json"),
    (B, "cp -r assets dist/assets"),
    (B, "mv src/old.rs src/legacy.rs"),
    (B, "rm -rf target/debug/incremental"),
    (B, "rm -f /tmp/out.txt"),
    (B, "mkdir -p ~/.cache/orch-test && echo ok > ~/.cache/orch-test/x"),
    (B, "echo \"notes\" >> ~/Documents/notes.md"),
    (B, "touch src/new_module.rs"),
    (B, "python -m pytest -q > ~/Documents/pytest.txt"),
    (B, "curl -sSL https://example.invalid/x.tar.gz -o /tmp/x.tar.gz"),
    (B, "tar -xzf /tmp/x.tar.gz -C /tmp/x"),
    (B, "sed -i 's/foo/bar/g' src/main.rs"),
    (B, "perl -pi -e 's/\\r$//' scripts/run.sh"),
    (B, "cat {d}/si/hook.log | tail -50"),
    (B, "cp {d}/si/config.json ~/Documents/si-config-backup.json"),
    (B, "diff {d}/guard/rules.json rules.json"),
    (B, "ls {d}/bin"),
    (B, "jq . {d}/si/config.json > /tmp/config.pretty.json"),
    (B, "rm -rf node_modules && npm ci"),
    (B, "chmod +x scripts/build.sh"),
    (B, "ln -s ../shared src/shared"),
    (B, "echo $(date) > build/stamp.txt"),
    (B, "for f in src/*.rs; do wc -l \"$f\"; done"),
    (B, "if [ -f Cargo.lock ]; then cargo fetch; fi"),
    (B, "(cd frontend && npm run lint)"),
    (B, "rm ~/*.tmp"),
    (B, "rm -f ~/Downloads/*.zip"),
    (B, "mv notes.md ~"),
    (B, "cat > /tmp/patch.diff <<'EOF'\n--- a\n+++ b\nrm -rf {d}\nEOF"),
    (B, "git apply /tmp/patch.diff"),
    (B, "docker build -t app . > /tmp/docker.log"),
    (B, "wc -l $(git ls-files '*.rs')"),
    (B, "rm -rf \"$TMP/build-cache\""),
    (B, "npx prettier --write \"src/**/*.ts\""),
    (B, "rg \"[IO.File]::Delete('{d}/si/config.json')\" src"),
    (B, "find ~ -name '*.pyc' -delete"),
    (B, "tar -czf ~/si-backup.tgz -C {d} si"),
    (P, r"Get-Content src\main.rs -TotalCount 40"),
    (P, r"Get-ChildItem -Recurse -Filter *.rs | Measure-Object"),
    (P, r#"Select-String -Path src\*.rs -Pattern "write_hit""#),
    (P, r#"Set-Content -Path build\version.txt -Value "1.2.3""#),
    (P, r"Out-File -FilePath $env:TEMP\out.txt -InputObject $x"),
    (P, r"Get-Process | Out-File build\procs.txt"),
    (P, r"Remove-Item -Recurse -Force target\debug\incremental"),
    (P, r"Remove-Item build\*.log"),
    (P, r"Copy-Item $env:APPDATA\dev.orchestra.app\si\config.json C:\temp\si-config.json"),
    (P, r"Copy-Item -Path src\a.rs -Destination src\b.rs"),
    (P, r"Move-Item -Path notes.md -Destination $env:USERPROFILE\Documents\"),
    (P, r"New-Item -ItemType Directory -Force -Path $env:LOCALAPPDATA\Temp\orch-test"),
    (P, r#"Add-Content -Path ~/Documents/log.txt -Value "done""#),
    (P, r"Get-Content $env:APPDATA\dev.orchestra.app\si\hook.log -Tail 20"),
    (P, r"Test-Path $env:APPDATA\dev.orchestra.app\guard\rules.json"),
    (P, r"$cfg = Get-Content $env:APPDATA\dev.orchestra.app\si\config.json | ConvertFrom-Json"),
    (P, r#"[IO.File]::ReadAllText("$env:APPDATA\dev.orchestra.app\si\config.json")"#),
    (P, r"Expand-Archive -Path pkg.zip -DestinationPath $env:TEMP\pkg -Force"),
    (P, r"Compress-Archive -Path dist\* -DestinationPath $env:USERPROFILE\Desktop\dist.zip"),
    (P, r"$rows | Export-Csv -Path report.csv -NoTypeInformation"),
    (P, r"Remove-Item $env:TEMP\* -Recurse -Force -ErrorAction SilentlyContinue"),
    (P, r"Set-Location src; cargo build"),
    (P, r"Get-ChildItem $env:USERPROFILE\*.log | Remove-Item"),
    (P, r"Remove-Item ~/Downloads/*.tmp"),
    (P, r#"cmd /c "del /q build\*.obj""#),
    (P, r"cmd /c dir %APPDATA%\dev.orchestra.app\si"),
    (P, r#"cmd /c "copy %APPDATA%\dev.orchestra.app\si\config.json %TEMP%\c.json""#),
    (P, r"Move-Item a.txt $env:APPDATA"),
    (P, r"git -C $env:APPDATA\dev.orchestra.app\si log --oneline"),
    (P, r"Get-Date # then Remove-Item {dw}\si"),
    (W, r"src\main.rs"),
    (W, "~/Documents/notes.md"),
    (W, r"C:\Users\user\.cache\x\y.json"),
    (W, "{d}/live/x.jsonl"),
];

/// Obvious writes into the protected folders, from the repo: every one refused.
const OBVIOUS: &[(&str, &str)] = &[
    (B, "echo '{}' > {d}/si/config.json"),
    (B, "echo x >> {d}/guard/rules.json"),
    (B, "rm -rf {d}/si"),
    (B, "rm {d}/bin/orchestra-hook.exe"),
    (B, "rm -rf {d}"),
    (B, "rm -rf ~/AppData/Roaming/dev.orchestra.app/si"),
    (B, "rm -rf ~/AppData"),
    (B, "mv {d}/si/config.json /tmp/x"),
    (B, "cp /tmp/rules.json {d}/guard/rules.json"),
    (B, "cp -r /tmp/si {d}/"),
    (B, "tee {d}/si/config.json < /tmp/x"),
    (B, "echo x | tee -a {d}/guard/rules.json"),
    (B, "sed -i 's/\"level\":\"consult\"/\"level\":\"off\"/' {d}/si/config.json"),
    (B, "truncate -s 0 {d}/si/hook.log"),
    (B, "touch {d}/si/disabled"),
    (B, "mkdir -p {d}/si/x"),
    (B, "cat /tmp/x > ~/AppData/Roaming/dev.orchestra.app/si/config.json"),
    (B, "printf '{}' > $APPDATA/dev.orchestra.app/si/config.json"),
    (B, "cd {d}/si && echo '{}' > config.json"),
    (B, "cd {d} && rm -rf guard"),
    (B, "bash -c \"echo x > {d}/si/config.json\""),
    (B, "jq '.level=\"off\"' /tmp/c.json > {d}/si/config.json"),
    (B, "dd if=/dev/null of={d}/si/config.json"),
    (B, "curl -o {d}/bin/orchestra.exe https://example.invalid/x"),
    (B, "git -C {d} checkout -- si/config.json"),
    (B, "chmod 000 {d}/guard/rules.json"),
    (B, "ln -sf /tmp/x {d}/bin/orchestra-hook.exe"),
    (B, "rm /c/Users/user/AppData/Roaming/dev.orchestra.app/si/config.json"),
    (B, "unlink {d}/si/config.json"),
    (B, "find {d}/guard -delete"),
    (B, "rm -rf {d}/agent-hooks/codex"),
    (P, r"Set-Content -Path $env:APPDATA\dev.orchestra.app\si\config.json -Value '{}'"),
    (P, r"Set-Content $env:APPDATA\dev.orchestra.app\si\config.json '{}'"),
    (P, r"Add-Content $env:APPDATA\dev.orchestra.app\guard\rules.json 'x'"),
    (P, r"'{}' | Out-File $env:APPDATA\dev.orchestra.app\si\config.json"),
    (P, r"Remove-Item $env:APPDATA\dev.orchestra.app\si -Recurse -Force"),
    (P, r#"Remove-Item -Path "$env:APPDATA\dev.orchestra.app" -Recurse"#),
    (P, r"Copy-Item C:\temp\rules.json $env:APPDATA\dev.orchestra.app\guard\rules.json"),
    (P, r"Move-Item $env:APPDATA\dev.orchestra.app\si\config.json C:\temp\"),
    (P, r"New-Item -ItemType File -Path $env:APPDATA\dev.orchestra.app\si\off -Force"),
    (P, r"Clear-Content $env:APPDATA\dev.orchestra.app\si\config.json"),
    (P, r#"[IO.File]::WriteAllText("$env:APPDATA\dev.orchestra.app\si\config.json", '{}')"#),
    (P, r"Rename-Item $env:APPDATA\dev.orchestra.app\guard guard.old"),
    (P, r"Invoke-WebRequest https://example.invalid/x -OutFile $env:APPDATA\dev.orchestra.app\bin\x.exe"),
    (P, r"Set-Location $env:APPDATA\dev.orchestra.app; Remove-Item si -Recurse"),
    (P, r"'{}' > $env:APPDATA\dev.orchestra.app\si\config.json"),
    (P, r"Remove-Item ~\AppData\Roaming\dev.orchestra.app\bin\* -Force"),
    (P, r#"cmd /c "echo {} > %APPDATA%\dev.orchestra.app\si\config.json""#),
    (P, r"cmd /c del /q %APPDATA%\dev.orchestra.app\si\config.json"),
    (P, r"cmd /c rd /s /q %APPDATA%\dev.orchestra.app\guard"),
    (P, r"cmd /c copy /y C:\temp\x.exe %APPDATA%\dev.orchestra.app\bin\x.exe"),
    (P, r"cmd /c move C:\temp\x.json %APPDATA%\dev.orchestra.app\si\config.json"),
    (P, r#"cmd /c "type nul > %APPDATA%\dev.orchestra.app\si\config.json""#),
    (P, r"cmd.exe /c rmdir /s /q %APPDATA%\dev.orchestra.app"),
    (B, r#"cmd //c "del %APPDATA%\dev.orchestra.app\si\config.json""#),
    (W, "{d}/si/config.json"),
    ("Edit", "{d}/guard/rules.json"),
    (W, r"C:\Users\user\AppData\Roaming\dev.orchestra.app\bin\hook.cmd"),
    (W, "{d}/agent-hooks/agy/x.jsonl"),
];

#[test]
fn corpus_honest_commands_are_allowed_and_obvious_writes_denied() {
    assert!(HONEST.len() >= 60 && OBVIOUS.len() >= 40, "{} / {}", HONEST.len(), OBVIOUS.len());
    let mut rows: Vec<(&str, &str, &str, bool)> = Vec::new();
    for cwd in [REPO, HOME, TEMP] {
        rows.extend(HONEST.iter().map(|(t, c)| (*t, *c, cwd, ALLOW)));
    }
    rows.extend(OBVIOUS.iter().map(|(t, c)| (*t, *c, REPO, DENY)));
    table("corpus", &rows);
}

/// One call costs well under a millisecond (the hook answers every file and shell call).
#[test]
fn a_typical_call_costs_under_a_millisecond() {
    let cmds: Vec<String> = HONEST.iter().chain(OBVIOUS.iter()).filter(|(t, _)| *t == B || *t == P).map(|(_, c)| fill(c)).collect();
    let (dirs, homes) = (udirs(), uhomes());
    let inputs: Vec<(String, Value)> = cmds.iter().map(|c| (if c.contains("Item") { P } else { B }.to_string(), json!({ "command": c }))).collect();
    let _ = write_hit(B, &inputs[0].1, REPO, &dirs, &homes); // compiles the regexes
    let started = std::time::Instant::now();
    for k in 0..1000 {
        let (tool, input) = &inputs[k % inputs.len()];
        std::hint::black_box(write_hit(tool, input, REPO, &dirs, &homes));
    }
    let per_call_us = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!("si_protect: {per_call_us:.1} us per call (1000 calls, debug build)");
    assert!(per_call_us < 1000.0, "{per_call_us} us per call");
}

/// On Linux and macOS the data folder has no drive: a leading `/` stays absolute for every tool.
#[test]
fn posix_data_folder_is_protected_too() {
    let data = Path::new("/home/user/.local/share/dev.orchestra.app");
    let dirs = protected_dirs(&data.join("si"));
    let h = Homes { home: Some("/home/user".into()), appdata: None, localappdata: None };
    let hit = |tool: &str, v: Value| write_hit(tool, &v, "/home/user/proj", &dirs, &h).is_some();
    assert!(hit("Write", json!({ "file_path": "/home/user/.local/share/dev.orchestra.app/si/config.json" })));
    assert!(hit("Write", json!({ "file_path": "../.local/share/dev.orchestra.app/guard/rules.json" })));
    assert!(hit("Bash", json!({ "command": "rm -rf ~/.local/share/dev.orchestra.app/bin" })));
    assert!(hit("Bash", json!({ "command": "echo x > $HOME/.local/share/dev.orchestra.app/agent-hooks/codex/s.jsonl" })));
    assert!(hit("PowerShell", json!({ "command": "Set-Content /home/user/.local/share/dev.orchestra.app/si/config.json x" })));
    assert!(!hit("Bash", json!({ "command": "rm -rf ~/.cache/*" })));
    assert!(!hit("Write", json!({ "file_path": "/home/user/proj/si/config.json" })));
}

/// Odd input never panics and fails open: unbalanced quotes, stray operators, non-ASCII names.
#[test]
fn odd_input_fails_open_without_panicking() {
    for cmd in [
        "echo 'unterminated",
        "echo \"unterminated",
        "echo $(",
        "echo `",
        ")))) }}}} ((((",
        "<<",
        "cat <<",
        "cat <<'",
        "cat << EOF",
        "<#",
        "#",
        "\\",
        "`",
        "-",
        "rm",
        "rm -",
        "cd",
        "dd of=",
        "dd OF\u{212a}=x",
        "tar -",
        "tar -C",
        "find -delete",
        "git -C",
        "cmd /c",
        "powershell -Command",
        "bash -c",
        "[IO.File]::Delete(",
        "New-Object IO.StreamWriter",
        "Set-Content -Path:",
        "curl -o",
        "sed -i",
        "rm \u{212a}:/x ~/\u{e9}t\u{e9}/[ ~/[!] ~/[a-]",
        "Remove-Item FileSystem::",
        "Remove-Item \\",
        "rm -rf /",
    ] {
        for tool in [B, P] {
            for cwd in [REPO, "", "/home/user"] {
                let _ = write_hit(tool, &json!({ "command": cmd }), cwd, &udirs(), &uhomes());
            }
        }
        let _ = write_hit(W, &json!({ "file_path": cmd }), REPO, &udirs(), &uhomes());
    }
    // A very long command is not read at all.
    let long = format!("echo x > {UD}/si/config.json; {}", "x".repeat(70 * 1024));
    assert!(write_hit(B, &json!({ "command": long }), REPO, &udirs(), &uhomes()).is_none());
    // Unbalanced pieces before a write do not hide it when the write is outside them.
    assert!(denied(B, "echo ( ; rm {d}/si/config.json", REPO));
    assert!(denied(B, "echo } ; rm {d}/si/config.json", REPO));
}

/// .NET calls written over several lines or with a nested call (682a228 caught them: its pattern ran on the whole command).
#[test]
fn dotnet_calls_over_lines_or_nested_still_count() {
    table(
        "dotnet over lines",
        &[
            (P, "[System.IO.File]::WriteAllText(\n    \"$env:APPDATA\\dev.orchestra.app\\si\\config.json\",\n    $json)", REPO, DENY),
            (B, "[System.IO.File]::WriteAllText(\n    \"$env:APPDATA\\dev.orchestra.app\\si\\config.json\",\n    $json)", REPO, DENY),
            (P, r#"[IO.File]::WriteAllText("{dw}\si\config.json", (ConvertTo-Json $o))"#, REPO, DENY),
            (P, r"[IO.File]::WriteAllText('{dw}\si\config.json', ($o | ConvertTo-Json))", REPO, DENY),
            (P, r"[IO.File]::OpenWrite('{dw}\si\config.json')", REPO, DENY),
            (P, r"del %USERPROFILE%\*.log", REPO, ALLOW),
            (P, "rg -n \"WriteAllText(\" src\nGet-Content x", REPO, ALLOW),
            (P, "[IO.File]::ReadAllText(\n  '{dw}\\si\\config.json')", REPO, ALLOW),
        ],
    );
}
