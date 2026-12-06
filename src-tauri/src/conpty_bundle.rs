//! Our own ConPTY: conpty.dll + OpenConsole.exe from the official Microsoft.Windows.Console.ConPTY package (MIT),
//! embedded in the exe and extracted to the data folder at startup.
//!
//! Why: portable-pty uses kernel32's ConPTY (the system conhost) unless it can load a
//! conpty.dll by name. The Windows 10 conhost (19041-19045) predates ConPTY mouse support:
//! clicks never reach terminal apps (Claude Code, vim, htop over ssh…). With this
//! module's conpty.dll ALREADY LOADED in the process (LoadLibraryW with the full path), portable-pty's
//! LoadLibrary("conpty.dll") returns that same module, and conpty.dll launches the OpenConsole.exe next to it.
//!
//! Careful: portable-pty decides only once per process (lazy_static), on the first PTY. init() must be
//! called before opening any.
//!
//! By default it is only used on Windows 10 (build < 22000); on Windows 11 the system one stays.
//! ORCHESTRA_CONPTY=bundled|system forces it. If something fails, the system one is used and the reason
//! is written to conpty.log, in the data folder.

use std::path::Path;

/// Version of the NuGet package vendored in src-tauri/vendor/conpty (see its README.md).
pub const PACKAGE_VERSION: &str = "1.25.261109001";
/// Environment variable that forces the choice: bundled or system.
pub const ENV_VAR: &str = "ORCHESTRA_CONPTY";
/// First Windows 11 build: from here on the system ConPTY already forwards the mouse.
const FIRST_GOOD_SYSTEM_BUILD: u32 = 22000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The embedded conpty.dll + OpenConsole.exe.
    Bundled,
    /// kernel32's (the system conhost): nothing is loaded.
    System,
}

/// Pure decision. build is the real Windows build (0 = could not be read) and env the value of ORCHESTRA_CONPTY.
pub fn decide(build: u32, env: Option<&str>) -> Choice {
    match env.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("bundled") => Choice::Bundled,
        Some("system") => Choice::System,
        // Any other value (or none): based on the Windows version.
        _ if build != 0 && build < FIRST_GOOD_SYSTEM_BUILD => Choice::Bundled,
        _ => Choice::System,
    }
}

/// Decides, extracts and preloads. Call once at startup, before opening any PTY. Never fails
/// outwards: if the bundled one cannot be used, the system one is used. Leaves one line in data_dir/conpty.log.
pub fn init(data_dir: &Path) {
    let build = windows_build();
    let env = std::env::var(ENV_VAR).ok();
    let line = match decide(build, env.as_deref()) {
        Choice::System => format!("system (Windows build {build}, {ENV_VAR}={})", env.as_deref().unwrap_or("-")),
        Choice::Bundled => {
            let t0 = std::time::Instant::now();
            match use_bundled(data_dir) {
                Ok(dir) => format!("bundled {PACKAGE_VERSION} (Windows build {build}) from {} in {} ms", dir.display(), t0.elapsed().as_millis()),
                Err(e) => format!("bundled {PACKAGE_VERSION} FAILED, using system (Windows build {build}): {e}"),
            }
        }
    };
    // Log: one line per startup (it is overwritten; the app has no other log on disk).
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(data_dir.join("conpty.log"), format!("conpty: {line}\n"));
}

/// Extracts to base/conpty/<version>-<hash> and preloads conpty.dll. Returns the folder used.
pub fn use_bundled(base: &Path) -> Result<std::path::PathBuf, String> {
    let dir = imp::extract(base)?;
    imp::preload(&dir)?;
    Ok(dir)
}

/// Real Windows build (RtlGetVersion: GetVersionEx lies without a manifest). 0 if it could not be read.
pub fn windows_build() -> u32 {
    imp::windows_build()
}

/// Path of the conpty.dll loaded in this process, if any.
#[cfg(test)]
pub fn loaded_dll() -> Option<std::path::PathBuf> {
    imp::loaded_dll()
}

/// main() does not run in tests: with ORCHESTRA_CONPTY=bundled, the whole suite uses the bundled ConPTY
/// (extracted to a fixed temp folder). Called by pty::spawn. If it fails, it panics: no false greens.
#[cfg(test)]
pub fn test_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if decide(FIRST_GOOD_SYSTEM_BUILD, std::env::var(ENV_VAR).ok().as_deref()) == Choice::Bundled {
            use_bundled(&test_dir()).expect("ORCHESTRA_CONPTY=bundled but it could not be preloaded");
        }
    });
}

/// Temp folder for the tests (never the app's data folder).
#[cfg(test)]
pub fn test_dir() -> std::path::PathBuf {
    std::env::temp_dir().join("orchestra-conpty-test")
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod imp {
    use sha2::{Digest, Sha256};
    use std::ffi::c_void;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    const DLL_NAME: &str = "conpty.dll";
    const HOST_NAME: &str = "OpenConsole.exe";
    static DLL: &[u8] = include_bytes!("../vendor/conpty/conpty.dll");
    static HOST: &[u8] = include_bytes!("../vendor/conpty/OpenConsole.exe");
    /// SHA-256 of the vendored binaries (the same as in vendor/conpty/README.md; a test watches it).
    pub const DLL_SHA256: &str = "e971856f89748dc3b458125e9afdd79b5e9574a7c937676116d3cbbd3b71f492";
    pub const HOST_SHA256: &str = "b17e48b07ef153b420f0a6e178bacd31fb4c3390e21ae746586213fc0719a775";

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, buf: *mut u16, len: u32) -> u32;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn CreatePipe(read: *mut *mut c_void, write: *mut *mut c_void, attrs: *const c_void, size: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
        fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry) -> i32;
    }

    #[repr(C)]
    struct ProcessEntry {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        exe: [u16; 260],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    type CreateFn = unsafe extern "system" fn(Coord, *mut c_void, *mut c_void, u32, *mut *mut c_void) -> i32;
    type CloseFn = unsafe extern "system" fn(*mut c_void);

    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }

    pub fn windows_build() -> u32 {
        let mut info = OsVersionInfoW { size: std::mem::size_of::<OsVersionInfoW>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
        // SAFETY: the struct has the size it declares and RtlGetVersion only fills it in.
        if unsafe { RtlGetVersion(&mut info) } == 0 {
            info.build
        } else {
            0
        }
    }

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    fn file_matches(path: &Path, sha: &str) -> bool {
        std::fs::read(path).map(|b| sha256_hex(&b) == sha).unwrap_or(false)
    }

    /// Leaves a file with that exact content on disk. If it is already right it is not touched (another instance may
    /// have it open); otherwise it writes to its own temp file and renames it on top (atomic).
    fn ensure_file(path: &Path, bytes: &[u8], sha: &str) -> Result<(), String> {
        if file_matches(path, sha) {
            return Ok(());
        }
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
        let tmp = path.with_extension(format!("tmp-{}-{nanos}", std::process::id()));
        let written = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            // Another instance may have won the race: fine if what is there is already correct.
            if !file_matches(path, sha) {
                return Err(format!("could not write {}: {e}", path.display()));
            }
        }
        if file_matches(path, sha) {
            Ok(())
        } else {
            Err(format!("{} does not match its SHA-256 after writing", path.display()))
        }
    }

    /// Extracts both binaries to base/conpty/<version>-<hash> (one folder per version: an update
    /// never overwrites the ones an old instance has loaded). Verifies the SHA-256 of what ends up on disk.
    pub fn extract(base: &Path) -> Result<PathBuf, String> {
        let dir = base.join("conpty").join(format!("{}-{}", super::PACKAGE_VERSION, &DLL_SHA256[..12]));
        std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        ensure_file(&dir.join(HOST_NAME), HOST, HOST_SHA256)?;
        ensure_file(&dir.join(DLL_NAME), DLL, DLL_SHA256)?;
        Ok(dir)
    }

    pub fn loaded_dll() -> Option<PathBuf> {
        let name = wide(Path::new(DLL_NAME));
        // SAFETY: zero-terminated UTF-16 string; the buffer has the length passed.
        unsafe {
            let module = GetModuleHandleW(name.as_ptr());
            if module.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 1024];
            let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
            (n > 0 && n < buf.len()).then(|| PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
        }
    }

    fn same_file(a: &Path, b: &Path) -> bool {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }

    /// Does this process have a child with that executable name?
    fn has_child_named(name: &str) -> bool {
        const TH32CS_SNAPPROCESS: u32 = 0x2;
        // SAFETY: Toolhelp API with a struct of the declared size; the snapshot is closed at the end.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap as isize == -1 {
                return false;
            }
            let me = GetCurrentProcessId();
            let mut e: ProcessEntry = std::mem::zeroed();
            e.size = std::mem::size_of::<ProcessEntry>() as u32;
            let mut found = false;
            let mut more = Process32FirstW(snap, &mut e) != 0;
            while more {
                let len = e.exe.iter().position(|c| *c == 0).unwrap_or(e.exe.len());
                if e.parent == me && String::from_utf16_lossy(&e.exe[..len]).eq_ignore_ascii_case(name) {
                    found = true;
                    break;
                }
                more = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
            found
        }
    }

    /// Opens and closes a test pseudoconsole with the freshly loaded conpty.dll and checks that the host that
    /// starts is OpenConsole.exe. Measured: if conpty.dll cannot launch the OpenConsole.exe in its folder
    /// (missing, antivirus, AppLocker) it falls back SILENTLY to the system conhost, and mixing the new conpty.dll with
    /// an old conhost is untested. Better to find out here and stay with the full system one.
    fn probe(create: CreateFn, close: CloseFn) -> Result<(), String> {
        // SAFETY: our own pipes; the pseudoconsole is closed before returning; create/close are the symbols
        // exported by conpty.dll with the documented CreatePseudoConsole/ClosePseudoConsole signature.
        unsafe {
            let (mut in_r, mut in_w, mut out_r, mut out_w) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            if CreatePipe(&mut in_r, &mut in_w, std::ptr::null(), 0) == 0 {
                return Err(format!("CreatePipe failed: {}", std::io::Error::last_os_error()));
            }
            if CreatePipe(&mut out_r, &mut out_w, std::ptr::null(), 0) == 0 {
                let e = std::io::Error::last_os_error();
                CloseHandle(in_r);
                CloseHandle(in_w);
                return Err(format!("CreatePipe failed: {e}"));
            }
            let mut con: *mut c_void = std::ptr::null_mut();
            let hr = create(Coord { x: 80, y: 24 }, in_r, out_w, 0, &mut con);
            let ok = if hr != 0 {
                Err(format!("CreatePseudoConsole failed: HRESULT {hr:#x}"))
            } else if has_child_named(HOST_NAME) {
                Ok(())
            } else {
                Err(format!("{HOST_NAME} did not start (blocked by security software?)"))
            };
            // Nobody reads the output: that end is closed first so the host does not keep writing.
            CloseHandle(out_r);
            CloseHandle(in_w);
            if hr == 0 {
                close(con);
            }
            CloseHandle(in_r);
            CloseHandle(out_w);
            ok
        }
    }

    /// Loads dir/conpty.dll by its full path. From here on, any LoadLibrary("conpty.dll") in the
    /// process (portable-pty's) returns this module. The module stays loaded until the process ends.
    pub fn preload(dir: &Path) -> Result<(), String> {
        let dll = dir.join(DLL_NAME);
        if let Some(already) = loaded_dll() {
            return if same_file(&already, &dll) { Ok(()) } else { Err(format!("another conpty.dll is already loaded: {}", already.display())) };
        }
        if !dir.join(HOST_NAME).is_file() {
            return Err(format!("{HOST_NAME} is missing in {}", dir.display()));
        }
        let name = wide(&dll);
        // SAFETY: zero-terminated UTF-16 path of a file whose SHA-256 was just checked.
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module.is_null() {
            return Err(format!("LoadLibraryW({}) failed: {}", dll.display(), std::io::Error::last_os_error()));
        }
        // The three symbols portable-pty looks for: if any is missing it would silently go to kernel32's.
        let mut syms = [std::ptr::null_mut(); 3];
        for (i, sym) in [&b"CreatePseudoConsole\0"[..], b"ClosePseudoConsole\0", b"ResizePseudoConsole\0"].into_iter().enumerate() {
            // SAFETY: valid module and zero-terminated ASCII name.
            syms[i] = unsafe { GetProcAddress(module, sym.as_ptr()) };
            if syms[i].is_null() {
                // SAFETY: releases the reference taken above; nobody else has loaded it yet.
                unsafe { FreeLibrary(module) };
                return Err(format!("conpty.dll does not export {}", String::from_utf8_lossy(&sym[..sym.len() - 1])));
            }
        }
        // SAFETY: non-null pointers to exported functions with those signatures (the ConPTY API ones).
        let (create, close) = unsafe { (std::mem::transmute::<*mut c_void, CreateFn>(syms[0]), std::mem::transmute::<*mut c_void, CloseFn>(syms[1])) };
        if let Err(e) = probe(create, close) {
            // Unloaded: portable-pty's LoadLibrary("conpty.dll") will not find it and will use kernel32.
            // SAFETY: the only reference to the module; the test pseudoconsole is already closed.
            unsafe { FreeLibrary(module) };
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
mod imp {
    use std::path::{Path, PathBuf};

    pub fn windows_build() -> u32 {
        0
    }
    pub fn extract(_base: &Path) -> Result<PathBuf, String> {
        Err("no bundled ConPTY for this platform".into())
    }
    pub fn preload(_dir: &Path) -> Result<(), String> {
        Err("no bundled ConPTY for this platform".into())
    }
    #[cfg(test)]
    pub fn loaded_dll() -> Option<PathBuf> {
        None
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[path = "conpty_bundle_tests.rs"]
mod tests;
