use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const APP_ICON_RESOURCE_ID: u16 = 1;
const MANIFEST_RESOURCE_ID: u16 = 1;
const RT_MANIFEST: u16 = 24;

struct Props {
    version: String,
    version_quad: [u16; 4],
    company: String,
    product: String,
    copyright: String,
}

fn build_macos_drag() {
    println!("cargo:rerun-if-changed=src/drag_macos.m");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    println!("cargo:rerun-if-env-changed=SDKROOT");
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        arch => panic!("unsupported macOS architecture: {arch}"),
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("drag_macos.o");
    let archive = out.join("libinbound_drag.a");
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "clang", "-arch", arch])
        .args(["-fobjc-arc", "-fblocks", "-c", "src/drag_macos.m", "-o"])
        .arg(&object)
        .status()
        .expect("run macOS SDK clang");
    assert!(status.success(), "could not compile AppKit drag source");
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "libtool", "-static", "-o"])
        .arg(archive)
        .arg(object)
        .status()
        .expect("run macOS SDK libtool");
    assert!(status.success(), "could not archive AppKit drag source");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=inbound_drag");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=objc");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_macos_drag();
        return;
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set by Cargo"),
    );
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("expected crate under <repo>/src/DownloadManager.Desktop.Rust");

    let icon_path = repo_root.join("assets").join("app.ico");
    let props_path = repo_root.join("Directory.Build.props");
    let app_manifest_path = manifest_dir.join("resources").join("app.manifest");

    println!("cargo:rerun-if-changed={}", icon_path.display());
    println!("cargo:rerun-if-changed={}", props_path.display());
    println!("cargo:rerun-if-changed={}", app_manifest_path.display());
    for var in [
        "RC",
        "PATH",
        "WindowsSdkVerBinPath",
        "WindowsSdkDir",
        "WindowsSDKVersion",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }

    assert!(
        icon_path.is_file(),
        "missing application icon: {}",
        icon_path.display()
    );
    assert!(
        props_path.is_file(),
        "missing Directory.Build.props: {}",
        props_path.display()
    );
    assert!(
        app_manifest_path.is_file(),
        "missing application manifest: {}",
        app_manifest_path.display()
    );

    let props_xml = fs::read_to_string(&props_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", props_path.display()));
    let props = parse_directory_build_props(&props_xml);

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set by Cargo"));
    let rc_path = out_dir.join("inbound-desktop.rc");
    let res_path = out_dir.join("inbound-desktop.res");

    let rc_source = render_rc(&props, &icon_path, &app_manifest_path);
    fs::write(&rc_path, rc_source)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", rc_path.display()));

    let rc_exe = find_rc_exe();
    let output = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/c")
        .arg("65001")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", rc_exe.display()));

    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!(
            "Windows SDK rc.exe failed ({:?})\n  rc.exe: {}\n  stdout: {}\n  stderr: {}",
            output.status.code(),
            rc_exe.display(),
            stdout.trim(),
            stderr.trim(),
        );
    }

    assert!(
        res_path.is_file(),
        "rc.exe succeeded but did not produce {}",
        res_path.display()
    );

    println!(
        "cargo:rustc-link-arg-bin=inbound-desktop={}",
        res_path.display()
    );
}

fn parse_directory_build_props(xml: &str) -> Props {
    let cleaned = strip_xml_comments(xml);
    let version = extract_unique_tag(&cleaned, "Version");
    let company = extract_unique_tag(&cleaned, "Company");
    let product = extract_unique_tag(&cleaned, "Product");
    let copyright = extract_unique_tag(&cleaned, "Copyright");
    let version_quad = parse_version_quad(&version);
    Props {
        version,
        version_quad,
        company,
        product,
        copyright,
    }
}

fn strip_xml_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let Some(end) = after.find("-->") else {
            panic!("unterminated XML comment in Directory.Build.props");
        };
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    out
}

fn extract_unique_tag(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut matches = Vec::new();
    let mut search = xml;
    while let Some(start) = search.find(&open) {
        let after_open = &search[start + open.len()..];
        let Some(end) = after_open.find(&close) else {
            panic!("unterminated <{tag}> in Directory.Build.props");
        };
        let raw = after_open[..end].trim();
        matches.push(unescape_xml(raw));
        search = &after_open[end + close.len()..];
    }
    assert!(
        matches.len() == 1,
        "expected exactly one <{tag}> in Directory.Build.props, found {}",
        matches.len()
    );
    let value = matches.pop().unwrap();
    assert!(
        !value.is_empty(),
        "<{tag}> in Directory.Build.props must not be empty"
    );
    value
}

fn unescape_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn parse_version_quad(version: &str) -> [u16; 4] {
    let numeric = version.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = numeric.split('.').collect();
    assert!(
        (2..=4).contains(&parts.len()),
        "unsupported <Version> in Directory.Build.props: {version:?}"
    );
    let mut quad = [0u16; 4];
    for (slot, part) in quad.iter_mut().zip(parts) {
        *slot = part.parse::<u16>().unwrap_or_else(|e| {
            panic!("invalid numeric component {part:?} in <Version> {version:?}: {e}")
        });
    }
    quad
}

fn render_rc(props: &Props, icon_path: &Path, manifest_path: &Path) -> String {
    let [maj, min, pat, rev] = props.version_quad;
    let file_version_str = format!("{maj}.{min}.{pat}.{rev}");
    let icon_rc = escape_rc_path(icon_path);
    let manifest_rc = escape_rc_path(manifest_path);

    format!(
        r#"// Auto-generated by build.rs; do not edit.
{APP_ICON_RESOURCE_ID} ICON "{icon_rc}"
{MANIFEST_RESOURCE_ID} {RT_MANIFEST} "{manifest_rc}"

1 VERSIONINFO
FILEVERSION {maj},{min},{pat},{rev}
PRODUCTVERSION {maj},{min},{pat},{rev}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "{company}"
            VALUE "FileDescription", "{description}"
            VALUE "FileVersion", "{file_version}"
            VALUE "InternalName", "inbound-desktop"
            VALUE "LegalCopyright", "{copyright}"
            VALUE "OriginalFilename", "inbound-desktop.exe"
            VALUE "ProductName", "{product}"
            VALUE "ProductVersion", "{product_version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#,
        company = escape_rc_string(&props.company),
        description = escape_rc_string(&props.product),
        file_version = escape_rc_string(&file_version_str),
        copyright = escape_rc_string(&props.copyright),
        product = escape_rc_string(&props.product),
        product_version = escape_rc_string(&props.version),
    )
}

fn escape_rc_path(path: &Path) -> String {
    let raw = path.to_str().unwrap_or_else(|| {
        panic!(
            "non-UTF-8 resource path is not supported: {}",
            path.display()
        )
    });
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    escape_rc_string(stripped)
}

fn escape_rc_string(value: &str) -> String {
    assert!(
        !value.chars().any(|c| c.is_control()),
        "control characters are not supported in RC string: {value:?}"
    );
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str("\"\""),
            _ => out.push(ch),
        }
    }
    out
}

fn find_rc_exe() -> PathBuf {
    let arches = host_rc_arches();

    // 1. Explicit RC environment variable override.
    if let Some(rc_env) = env::var_os("RC")
        && !rc_env.is_empty()
    {
        let candidate = PathBuf::from(&rc_env);
        if candidate.is_file() {
            return candidate;
        }
        if candidate.components().count() == 1
            && let Some(found) = find_in_path(&rc_env)
        {
            return found;
        }
        panic!(
            "RC environment variable points to a missing executable: {}",
            candidate.display()
        );
    }

    // 2. rc.exe already on PATH (e.g. Developer Command Prompt / CI setup).
    if let Some(found) = find_in_path("rc.exe") {
        return found;
    }

    // 3. Windows SDK environment variables.
    if let Some(bin_ver) = env::var_os("WindowsSdkVerBinPath") {
        let base = PathBuf::from(bin_ver);
        if let Some(found) = check_arch_subdirs(&base, arches) {
            return found;
        }
        let direct = base.join("rc.exe");
        if direct.is_file() {
            return direct;
        }
    }

    if let Some(sdk_dir) = env::var_os("WindowsSdkDir") {
        let sdk_root = PathBuf::from(sdk_dir);
        if let Some(sdk_ver) = env::var_os("WindowsSDKVersion") {
            let ver = sdk_ver.to_string_lossy();
            let trimmed = ver.trim_matches(['\\', '/']);
            if !trimmed.is_empty() {
                let ver_dir = sdk_root.join("bin").join(trimmed);
                if let Some(found) = check_arch_subdirs(&ver_dir, arches) {
                    return found;
                }
            }
        }
        if let Some(found) = search_kit_root(&sdk_root, arches) {
            return found;
        }
    }

    // 4. Windows Registry Installed Roots (KitsRoot10, then KitsRoot81).
    for (key, value) in [
        (
            r"HKLM\SOFTWARE\Microsoft\Windows Kits\Installed Roots",
            "KitsRoot10",
        ),
        (
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots",
            "KitsRoot10",
        ),
        (
            r"HKLM\SOFTWARE\Microsoft\Windows Kits\Installed Roots",
            "KitsRoot81",
        ),
        (
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots",
            "KitsRoot81",
        ),
    ] {
        if let Some(kit_root) = query_registry_sz(key, value)
            && let Some(found) = search_kit_root(&kit_root, arches)
        {
            return found;
        }
    }

    // 5. Well-known Program Files Windows Kits locations.
    let mut fallback_roots = Vec::new();
    for env_key in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(pf) = env::var_os(env_key) {
            let pf_path = PathBuf::from(pf);
            fallback_roots.push(pf_path.join("Windows Kits").join("10"));
            fallback_roots.push(pf_path.join("Windows Kits").join("8.1"));
        }
    }
    fallback_roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10"));
    fallback_roots.push(PathBuf::from(r"C:\Program Files\Windows Kits\10"));

    for root in fallback_roots {
        if let Some(found) = search_kit_root(&root, arches) {
            return found;
        }
    }

    panic!(
        "could not locate Windows SDK rc.exe; install the Windows 10/11 SDK or set the RC environment variable"
    );
}

fn host_rc_arches() -> &'static [&'static str] {
    #[cfg(target_arch = "aarch64")]
    {
        &["arm64", "x64", "x86"]
    }
    #[cfg(target_arch = "x86_64")]
    {
        &["x64", "x86"]
    }
    #[cfg(target_arch = "x86")]
    {
        &["x86"]
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64", target_arch = "x86")))]
    {
        &["x64", "x86", "arm64"]
    }
}

fn find_in_path(exe: impl AsRef<Path>) -> Option<PathBuf> {
    let exe = exe.as_ref();
    let with_exe = exe.extension().is_none().then(|| exe.with_extension("exe"));
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
        if let Some(ref exe_name) = with_exe {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn check_arch_subdirs(dir: &Path, arches: &[&str]) -> Option<PathBuf> {
    for arch in arches {
        let candidate = dir.join(arch).join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn search_kit_root(kit_root: &Path, arches: &[&str]) -> Option<PathBuf> {
    let bin_dir = kit_root.join("bin");
    if !bin_dir.is_dir() {
        return None;
    }

    let mut versioned: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&bin_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if let Some(name) = entry.file_name().to_str()
                && let Some(parsed) = parse_sdk_version_dir(name)
            {
                versioned.push((parsed, path));
            }
        }
    }
    versioned.sort_by(|a, b| b.0.cmp(&a.0));

    for (_, ver_dir) in versioned {
        if let Some(found) = check_arch_subdirs(&ver_dir, arches) {
            return Some(found);
        }
    }

    // Older Windows Kits layouts (e.g. 8.1 or early 10) place rc.exe directly under bin\<arch>.
    check_arch_subdirs(&bin_dir, arches)
}

fn parse_sdk_version_dir(name: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = name.split('.').map(|p| p.parse::<u32>().ok()).collect();
    let parts = parts?;
    (parts.len() >= 2).then_some(parts)
}

fn query_registry_sz(key: &str, value: &str) -> Option<PathBuf> {
    let output = Command::new("reg.exe")
        .args(["query", key, "/v", value])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with(value) {
            continue;
        }
        if let Some((_, rhs)) = trimmed.split_once("REG_SZ") {
            let path = rhs.trim();
            if !path.is_empty() {
                return Some(PathBuf::from(path));
            }
        }
    }
    None
}
