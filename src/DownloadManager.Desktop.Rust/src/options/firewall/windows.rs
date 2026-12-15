use super::{BRIDGE, Change, TORRENT_RULE, WEB_RULE, WORKER};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::{Path, PathBuf};

fn program(app: &Path, change: &Change) -> Option<PathBuf> {
    match change {
        Change::Torrents { .. } => Some(app.join(WORKER)),
        Change::Web { bridge, .. } => [app.join(BRIDGE), app.join("web").join(BRIDGE)]
            .into_iter()
            .find(|p| p.to_str().is_some_and(|s| s.eq_ignore_ascii_case(bridge))),
    }
}

fn encode(s: &str) -> String {
    STANDARD.encode(
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
}

fn script(path: &str, change: &Change) -> String {
    // Never interpolate a Host path as PowerShell source. Only the matched
    // installation path, encoded as data, reaches the Windows prompt.
    let (name, rules) = match change {
        Change::Web { port, public, .. } => (WEB_RULE, format!(
            "New-NetFirewallRule -Group $owner -DisplayName $name -Direction Inbound -Action Allow -Program $program -Protocol TCP -LocalPort {port} -RemoteAddress LocalSubnet -Profile {} | Out-Null",
            if *public { "Private,Public" } else { "Private" })),
        Change::Torrents { remove: true } => (TORRENT_RULE, String::new()),
        Change::Torrents { remove: false } => (TORRENT_RULE,
            "foreach ($protocol in 'TCP','UDP') { New-NetFirewallRule -Group $owner -DisplayName $name -Direction Inbound -Action Allow -Program $program -Protocol $protocol -Profile Private,Public | Out-Null }".into()),
    };
    let data = encode(path);
    format!(
        r#"
$ErrorActionPreference = 'Stop'
try {{
    $env:PSModulePath = "$PSHOME\Modules"
    Import-Module "$PSHOME\Modules\NetSecurity\NetSecurity.psd1"
    $program = [Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('{data}'))
    $name = '{name}'
    $owner = 'Inbound.Desktop.Firewall.v1'
    $mine = @(Get-NetFirewallApplicationFilter -PolicyStore PersistentStore | Where-Object {{ $_.Program -eq $program }} | Get-NetFirewallRule)
    if ($mine | Where-Object {{ $_.Direction -eq 'Inbound' -and $_.Enabled -eq 'True' -and !($_.Action -eq 'Allow' -and $_.Group -ceq $owner -and $_.DisplayName -ceq $name) }}) {{ exit 4 }}
    $mine | Where-Object {{ $_.Direction -eq 'Inbound' -and $_.Action -eq 'Allow' -and $_.Group -ceq $owner -and $_.DisplayName -ceq $name }} | Remove-NetFirewallRule
    {rules}
    exit 0
}} catch {{ exit 1 }}
"#
    )
}

#[cfg(all(windows, not(test)))]
pub(super) fn run(change: Change) -> super::Outcome {
    use super::Outcome;
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    }
    let mut buf = [0u16; 512];
    // SAFETY: the supplied size is the writable buffer length in UTF-16 units.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Outcome::Failed;
    }
    let system = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    let Some(exe) = std::env::current_exe().ok() else {
        return Outcome::Failed;
    };
    let Some(app) = exe.parent() else {
        return Outcome::Failed;
    };
    let Some(file) = program(app, &change) else {
        return Outcome::Failed;
    };
    let Some(path) = file.to_str() else {
        return Outcome::Failed;
    };
    if !file.is_absolute()
        || path.starts_with(r"\\")
        || path.len() > 1000
        || path.chars().any(char::is_control)
        || !file.is_file()
        || file.symlink_metadata().ok().is_none_or(|m| m.is_symlink())
        || file
            .parent()
            .and_then(|p| p.symlink_metadata().ok())
            .is_none_or(|m| m.is_symlink())
    {
        return Outcome::Failed;
    }
    let payload = encode(&script(path, &change));
    let launch = format!(
        r#"
$ErrorActionPreference = 'Stop'
try {{
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = "$PSHOME\powershell.exe"
    $info.UseShellExecute = $true
    $info.Verb = 'runas'
    $info.Arguments = '-NoProfile -NonInteractive -EncodedCommand {payload}'
    $p = [Diagnostics.Process]::Start($info)
    if (!$p.WaitForExit(120000)) {{ exit 3 }}
    if ($p.ExitCode -eq 0) {{ exit 0 }}
    if ($p.ExitCode -eq 4) {{ exit 4 }}
}} catch {{
    if ($_.Exception.GetBaseException().NativeErrorCode -eq 1223) {{ exit 2 }}
}}
exit 1
"#
    );
    let result = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .current_dir(&system)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-EncodedCommand",
            &encode(&launch),
        ])
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match result.ok().and_then(|s| s.code()) {
        Some(0) => Outcome::Applied,
        Some(2) => Outcome::Declined,
        Some(3) => Outcome::TimedOut,
        Some(4) => Outcome::Conflict,
        _ => Outcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_installed_programs_and_reviewed_scope_are_used() {
        let app = Path::new("Inbound's folder");
        let bridge = app.join("web").join(BRIDGE);
        let web = Change::Web {
            bridge: bridge.to_str().unwrap().into(),
            port: 8123,
            public: false,
        };
        assert_eq!(program(app, &web).as_ref(), Some(&bridge));
        assert!(program(Path::new("Other"), &web).is_none());
        let rules = script(bridge.to_str().unwrap(), &web);
        assert!(rules.contains("-LocalPort 8123 -RemoteAddress LocalSubnet -Profile Private "));
        assert!(!rules.contains("Public") && !rules.contains("Inbound's folder"));
        let remove = script(WORKER, &Change::Torrents { remove: true });
        assert!(remove.contains(TORRENT_RULE));
        for code in [&rules, &remove] {
            assert!(code.contains(
                "$_.Action -eq 'Allow' -and $_.Group -ceq $owner -and $_.DisplayName -ceq $name"
            ));
            assert!(!code.contains(" -or "));
        }
        assert!(!remove.contains("Block") && !remove.contains("New-NetFirewallRule"));
    }
}
