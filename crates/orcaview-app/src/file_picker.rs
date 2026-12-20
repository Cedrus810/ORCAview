//! Native file pickers for Open and Save As.
//!
//! WSL has no desktop portal, so portal/GTK based dialogs cannot open there. Instead the
//! Windows picker is driven through PowerShell interop: the script travels base64-encoded
//! in `-EncodedCommand` (no shell quoting on either side) and prints the chosen path as
//! UTF-8. The dialog runs on a background thread; platforms without a picker fall back to
//! the in-app path prompt.

use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::Duration;

/// What the picked path is for, plus the per-purpose dialog settings. Paths are in the
/// app's own spelling (`/mnt/c/...` under WSL).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerPurpose {
    Open { initial_dir: Option<String> },
    /// Save As; `file_name` is the suggested file name.
    Save { file_name: String, initial_dir: Option<String> },
}

/// `Ok(Some(path))` = picked (in the app's path spelling), `Ok(None)` = cancelled.
pub type PickResult = Result<Option<String>, String>;

/// A picker that is currently open on a background thread.
pub struct PendingPicker {
    pub purpose: PickerPurpose,
    handle: Option<JoinHandle<PickResult>>,
}

impl PendingPicker {
    /// Take the result once the dialog has closed; `None` while it is still open.
    pub fn poll(&mut self) -> Option<PickResult> {
        let handle = self.handle.as_mut()?;
        if !handle.is_finished() {
            return None;
        }
        self.handle.take().and_then(|handle| handle.join().ok())
    }
}

impl std::fmt::Debug for PendingPicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingPicker")
            .field("purpose", &self.purpose)
            .field("open", &self.handle.is_some())
            .finish()
    }
}

/// How often the UI checks whether the picker has closed.
pub const PICK_POLL_INTERVAL: Duration = Duration::from_millis(150);

/// Extensions of the Save filter, in filter order (the dialog returns a 1-based index).
const SAVE_EXTENSIONS: [&str; 5] = [".orcaview.json", ".xyz", ".pdb", ".mol2", ".inp"];
const OPEN_FILTER: &str = "支持的格式 (*.orcaview.json;*.xyz;*.pdb;*.cif;*.mmcif;*.mol2;*.inp;*.out;*_trj.xyz;*.cube;*.cub)|\
     *.orcaview.json;*.xyz;*.pdb;*.cif;*.mmcif;*.mol2;*.inp;*.out;*_trj.xyz;*.cube;*.cub|\
     ORCAview 项目 (*.orcaview.json)|*.orcaview.json|XYZ (*.xyz;*_trj.xyz)|*.xyz;*_trj.xyz|\
     PDB (*.pdb)|*.pdb|mmCIF (*.cif;*.mmcif)|*.cif;*.mmcif|MOL2 (*.mol2)|*.mol2|\
     ORCA 输入 (*.inp)|*.inp|ORCA 输出 (*.out)|*.out|Cube (*.cube;*.cub)|*.cube;*.cub|所有文件 (*.*)|*.*";
const SAVE_FILTER: &str = "ORCAview 项目 (*.orcaview.json)|*.orcaview.json|XYZ 坐标 (*.xyz)|*.xyz|\
     PDB (*.pdb)|*.pdb|MOL2 (*.mol2)|*.mol2|ORCA 输入 (*.inp)|*.inp";

/// `true` when a native picker can be opened on this system.
pub fn native_picker_available() -> bool {
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        is_wsl()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        false
    }
}

/// Open the native picker on a background thread so the UI keeps running.
pub fn spawn(purpose: PickerPurpose) -> PendingPicker {
    let script = build_script(&purpose);
    let handle = std::thread::spawn(move || {
        let picked = run_powershell(&script)?;
        log::info!("file picker finished: {picked:?}");
        Ok(picked.map(|path| match windows_to_wsl_path(&path) {
            Some(host) if is_wsl() => host,
            _ => path,
        }))
    });
    PendingPicker {
        purpose,
        handle: Some(handle),
    }
}

#[cfg(target_os = "linux")]
fn is_wsl() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|release| {
            let release = release.to_ascii_lowercase();
            release.contains("microsoft") || release.contains("wsl")
        })
        .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn is_wsl() -> bool {
    false
}

/// `C:\dir\file` → `/mnt/c/dir/file`; `None` unless `input` is an absolute drive path.
pub(crate) fn windows_to_wsl_path(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !(bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return None;
    }
    Some(format!(
        "/mnt/{}{}",
        input[..1].to_ascii_lowercase(),
        input[2..].replace('\\', "/")
    ))
}

/// `/mnt/c/dir/file` → `C:\dir\file`; `None` for paths outside the Windows-drive mounts.
pub(crate) fn wsl_to_windows_path(input: &str) -> Option<String> {
    let (drive, tail) = input.strip_prefix("/mnt/")?.split_once('/')?;
    if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(format!(
        "{}:\\{}",
        drive.to_ascii_uppercase(),
        tail.replace('/', "\\")
    ))
}

fn ps_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// 1-based Save filter whose extension `file_name` already carries; the first otherwise.
fn save_filter_index(file_name: &str) -> usize {
    let lower = file_name.to_ascii_lowercase();
    SAVE_EXTENSIONS
        .iter()
        .position(|ext| lower.ends_with(ext))
        .map_or(1, |position| position + 1)
}

/// The dialog script for `purpose`, with every setting baked in.
fn build_script(purpose: &PickerPurpose) -> String {
    // Under WSL the dialog only understands Windows paths, so a directory outside the drive
    // mounts is left to the dialog's default.
    let initial_dir = purpose.initial_dir().and_then(|dir| {
        if is_wsl() {
            wsl_to_windows_path(dir)
        } else {
            Some(dir.to_string())
        }
    });

    let dialog = match purpose {
        PickerPurpose::Open { .. } => {
            "$dialog = New-Object System.Windows.Forms.OpenFileDialog\n$dialog.CheckFileExists = $true\n".to_string()
        }
        PickerPurpose::Save { file_name, .. } => format!(
            "$dialog = New-Object System.Windows.Forms.SaveFileDialog\n\
             $dialog.OverwritePrompt = $true\n\
             $dialog.FileName = {}\n\
             $dialog.FilterIndex = {}\n",
            ps_quote(file_name),
            save_filter_index(file_name)
        ),
    };
    let report = match purpose {
        // The common dialog cannot be trusted to append a double extension, so finish a
        // bare name from the selected filter. An extension that is already there is the
        // user's choice and is kept.
        PickerPurpose::Save { .. } => {
            let extensions = SAVE_EXTENSIONS
                .iter()
                .map(|ext| ps_quote(ext))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "$extensions = {extensions}\n\
                 $chosen = $dialog.FileName\n\
                 $known = $false\n\
                 foreach ($ext in $extensions) {{ if ($chosen.EndsWith($ext, [System.StringComparison]::OrdinalIgnoreCase)) {{ $known = $true }} }}\n\
                 if (-not $known -and $dialog.FilterIndex -ge 1 -and $dialog.FilterIndex -le $extensions.Count) {{\n\
                 \x20   $chosen = [System.IO.Path]::Combine([System.IO.Path]::GetDirectoryName($chosen), \
                 [System.IO.Path]::GetFileNameWithoutExtension($chosen) + $extensions[$dialog.FilterIndex - 1])\n\
                 }}\n\
                 [Console]::Out.WriteLine($chosen)\n"
            )
        }
        PickerPurpose::Open { .. } => "[Console]::Out.WriteLine($dialog.FileName)\n".to_string(),
    };

    SCRIPT
        .replacen("__DIALOG__", &dialog, 1)
        .replacen("__REPORT__", &report, 1)
        .replacen(
            "__INITIAL_DIR__",
            &initial_dir
                .map(|dir| format!("$dialog.InitialDirectory = {}\n", ps_quote(&dir)))
                .unwrap_or_default(),
            1,
        )
        .replacen("__TITLE__", &ps_quote(purpose.title()), 1)
        .replacen("__FILTER__", &ps_quote(purpose.filter()), 1)
}

impl PickerPurpose {
    fn title(&self) -> &'static str {
        match self {
            PickerPurpose::Open { .. } => "打开文件 / 项目 - ORCAview",
            PickerPurpose::Save { .. } => "保存 / 另存为 - ORCAview",
        }
    }

    fn filter(&self) -> &'static str {
        match self {
            PickerPurpose::Open { .. } => OPEN_FILTER,
            PickerPurpose::Save { .. } => SAVE_FILTER,
        }
    }

    fn initial_dir(&self) -> Option<&str> {
        match self {
            PickerPurpose::Open { initial_dir } | PickerPurpose::Save { initial_dir, .. } => {
                initial_dir.as_deref()
            }
        }
    }
}

const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Windows.Forms;
public static class OrcaviewForeground { [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); }
public sealed class OrcaviewOwner : IWin32Window {
    readonly IntPtr handle;
    public OrcaviewOwner(IntPtr handle) { this.handle = handle; }
    public IntPtr Handle { get { return handle; } }
}
'@ -ReferencedAssemblies System.Windows.Forms
__DIALOG____INITIAL_DIR__$dialog.Title = __TITLE__
$dialog.Filter = __FILTER__
$dialog.AddExtension = $true
# Own the dialog to the window that had focus (the viewer) so it stays on top of it.
$foreground = [OrcaviewForeground]::GetForegroundWindow()
if ($foreground -eq [IntPtr]::Zero) { $result = $dialog.ShowDialog() }
else { $result = $dialog.ShowDialog((New-Object OrcaviewOwner $foreground)) }
if ($result -eq [System.Windows.Forms.DialogResult]::OK) {
__REPORT__}
exit 0
"#;

/// Run a PowerShell script and return its first non-empty stdout line.
fn run_powershell(script: &str) -> Result<Option<String>, String> {
    let encoded = base64(&script.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let mut command = Command::new("powershell.exe");
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-EncodedCommand",
            &encoded,
        ])
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: never flash a console behind the dialog.
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .output()
        .map_err(|err| format!("无法启动 powershell.exe: {err}"))?;
    if !output.status.success() {
        return Err(powershell_error(&output.stderr));
    }
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string);
    Ok(line)
}

/// The `<S S="Error">` messages of PowerShell's CLIXML stderr, or the plain text.
fn powershell_error(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let marker = "S=\"Error\">";
    let mut messages: Vec<String> = Vec::new();
    let mut rest = text.as_ref();
    while let Some(start) = rest.find(marker) {
        let after = &rest[start + marker.len()..];
        let end = after.find('<').unwrap_or(after.len());
        messages.push(after[..end].to_string());
        rest = &after[end..];
    }
    if messages.is_empty() {
        messages.push(
            text.replace("<Objs", "\n<Objs")
                .chars()
                .filter(|c| *c != '\r')
                .collect(),
        );
    }
    messages
        .join(" | ")
        .replace("_x000D__x000A_", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .chars()
        .take(400)
        .collect()
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .chain(std::iter::repeat(&0).take(3 - chunk.len()))
            .fold(0u32, |acc, byte| (acc << 8) | u32::from(*byte));
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_paths_map_onto_the_wsl_mount() {
        assert_eq!(
            windows_to_wsl_path(r"C:\Users\a\b.xyz").as_deref(),
            Some("/mnt/c/Users/a/b.xyz")
        );
        assert_eq!(
            windows_to_wsl_path("d:/x/y.pdb").as_deref(),
            Some("/mnt/d/x/y.pdb")
        );
        assert_eq!(windows_to_wsl_path(r"relative\file.xyz"), None);
        assert_eq!(windows_to_wsl_path("/mnt/c/a.xyz"), None);
    }

    #[test]
    fn wsl_mount_paths_map_back_onto_windows_drives() {
        assert_eq!(
            wsl_to_windows_path("/mnt/c/Users/a/b.xyz").as_deref(),
            Some(r"C:\Users\a\b.xyz")
        );
        assert_eq!(wsl_to_windows_path("/home/miroslava/a.xyz"), None);
        assert_eq!(wsl_to_windows_path("/mnt/c"), None);
    }

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        // UTF-16LE of "AB" is 41 00 42 00.
        let encoded: Vec<u8> = "AB".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(base64(&encoded), "QQBCAA==");
    }

    #[test]
    fn open_script_bakes_in_title_filter_and_directory() {
        let script = build_script(&PickerPurpose::Open {
            initial_dir: Some("/mnt/c/Users/me/Desktop".into()),
        });
        assert!(script.contains("System.Windows.Forms.OpenFileDialog"));
        let expected_dir = if is_wsl() {
            r"C:\Users\me\Desktop"
        } else {
            "/mnt/c/Users/me/Desktop"
        };
        assert!(script.contains(&format!("$dialog.InitialDirectory = '{expected_dir}'")));
        assert!(script.contains("$dialog.Title = '打开文件 / 项目 - ORCAview'"));
        assert!(script.contains("$dialog.CheckFileExists = $true"));
        assert!(!script.contains("__"));
    }

    #[test]
    fn save_script_quotes_the_file_name_and_repairs_the_extension() {
        let script = build_script(&PickerPurpose::Save {
            file_name: r"it's .orcaview name".into(),
            initial_dir: None,
        });
        assert!(script.contains("System.Windows.Forms.SaveFileDialog"));
        assert!(script.contains(r"$dialog.FileName = 'it''s .orcaview name'"));
        // A bare name starts on the first filter, a known extension pre-selects its own.
        assert!(script.contains("$dialog.FilterIndex = 1\n"));
        assert!(build_script(&PickerPurpose::Save {
            file_name: "a.xyz".into(),
            initial_dir: None,
        })
        .contains("$dialog.FilterIndex = 2\n"));
        assert!(!script.contains("InitialDirectory"));
        assert!(script.contains(
            "$extensions = '.orcaview.json', '.xyz', '.pdb', '.mol2', '.inp'"
        ));
        assert!(!script.contains("__"));

        // Under WSL the dialog cannot reach the Linux filesystem, so no directory is passed.
        if is_wsl() {
            let script = build_script(&PickerPurpose::Save {
                file_name: "a.xyz".into(),
                initial_dir: Some("/home/me".into()),
            });
            assert!(!script.contains("InitialDirectory"));
        }
    }

    #[test]
    fn powershell_errors_are_reduced_to_their_message() {
        let stderr = br##"#< CLIXML
<Objs Version="1.1.0.1" xmlns="http://schemas.microsoft.com/powershell/2004/04"><S S="Error">Add-Type : _x000D__x000A_missing &lt;type&gt;</S><S S="Error">second</S></Objs>
"##;
        assert_eq!(powershell_error(stderr), "Add-Type :  missing <type> | second");
        assert_eq!(powershell_error(b"plain failure"), "plain failure");
    }

    /// Exercises the real interop path: encoded command, hidden console, UTF-8 stdout.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    fn powershell_round_trips_a_non_ascii_path() {
        if !native_picker_available() {
            return;
        }
        let script = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n\
                      [Console]::Out.WriteLine('C:\\桌面\\水分子.xyz')\n\
                      [Console]::Out.WriteLine('')\n";
        assert_eq!(
            run_powershell(script),
            Ok(Some("C:\\桌面\\水分子.xyz".to_string()))
        );
        assert!(run_powershell("throw 'boom'\n").unwrap_err().contains("boom"));
    }

    /// Opens the real dialog and prints what comes back, so it needs somebody (or a UI
    /// automation) at the keyboard: `cargo test -p orcaview-app real_dialog -- --ignored`.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    #[test]
    #[ignore]
    fn real_dialog_returns_the_picked_file() {
        if !native_picker_available() {
            return;
        }
        let mut picker = spawn(PickerPurpose::Open {
            initial_dir: Some("/mnt/c/Users/canna/Desktop/ORCAview/samples".into()),
        });
        let result = loop {
            if let Some(result) = picker.poll() {
                break result;
            }
            std::thread::sleep(PICK_POLL_INTERVAL);
        };
        eprintln!("picker result: {result:?}");
        assert!(!matches!(result, Err(_)), "{result:?}");
    }
}
