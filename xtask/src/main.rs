//! Pure-Rust build & packaging tool for foenixZones.app, DMG, and PKG installers.
//!
//! Usage:
//!   cargo run -p xtask -- app
//!   cargo run -p xtask -- installers
//!   cargo run -p xtask -- install
//!
//! Environment variables (all optional):
//!   BUILD_DIR           Work directory (default: $TMPDIR/foenixzones-build). Must not be inside
//!                       Dropbox/iCloud because extended attributes break code signing.
//!   SIGN_IDENTITY       "Developer ID Application: Name (TEAMID)" (default: "-" for ad-hoc)
//!   INSTALLER_IDENTITY  "Developer ID Installer: Name (TEAMID)"
//!   NOTARY_PROFILE      notarytool keychain profile (xcrun notarytool store-credentials ...)
//!   UNIVERSAL           Set to "1" to require both aarch64-apple-darwin and x86_64-apple-darwin

use std::env;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

const MIN_MACOS: &str = "11.0";
const ARM64_TARGET: &str = "aarch64-apple-darwin";
const X86_64_TARGET: &str = "x86_64-apple-darwin";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("app");
    let res = match cmd {
        "app" => build_app().map(|_| ()),
        "installers" | "dmg" => build_installers(),
        "install" => install_app(),
        other => Err(format!(
            "unknown xtask command '{other}' (expected: app, installers, install)"
        )),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn project_root() -> Result<PathBuf, String> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map(|p| p.to_path_buf())
        .ok_or_else(|| "could not locate project root".to_string())
}

fn read_version(root: &Path) -> Result<String, String> {
    let toml = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("failed to read Cargo.toml: {e}"))?;
    let mut in_package = false;
    for line in toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if in_package
            && let Some(rest) = trimmed.strip_prefix("version")
            && let Some((_, val)) = rest.split_once('=')
        {
            let v = val.trim().trim_matches('"');
            if !v.is_empty() {
                return Ok(v.to_string());
            }
        }
    }
    Err("could not find [package] version in Cargo.toml".to_string())
}

fn build_dir() -> PathBuf {
    if let Ok(d) = env::var("BUILD_DIR")
        && !d.is_empty()
    {
        return PathBuf::from(d);
    }
    let tmp = env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(tmp).join("foenixzones-build")
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("failed to spawn {:?}: {e}", cmd.get_program()))?;
    if !status.success() {
        return Err(format!(
            "command {:?} failed with status {}",
            cmd.get_program(),
            status
        ));
    }
    Ok(())
}

fn run_capture(cmd: &mut Command) -> Result<String, String> {
    let out = cmd
        .output()
        .map_err(|e| format!("failed to spawn {:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "command {:?} failed ({}): {}",
            cmd.get_program(),
            out.status,
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn rust_target_installed(target: &str) -> bool {
    let Ok(sysroot) = run_capture(Command::new("rustc").args(["--print", "sysroot"])) else {
        return false;
    };
    Path::new(&sysroot)
        .join("lib")
        .join("rustlib")
        .join(target)
        .is_dir()
}

fn build_app() -> Result<(PathBuf, String, Vec<String>), String> {
    let root = project_root()?;
    let version = read_version(&root)?;
    let bdir = build_dir();
    let app = bdir.join("foenixZones.app");
    let sign_identity = env::var("SIGN_IDENTITY").unwrap_or_else(|_| "-".to_string());
    let require_universal = env::var("UNIVERSAL").as_deref() == Ok("1");

    fs::create_dir_all(&bdir).map_err(|e| format!("mkdir {}: {e}", bdir.display()))?;
    fs::create_dir_all(root.join("dist")).map_err(|e| format!("mkdir dist: {e}"))?;

    let has_arm = rust_target_installed(ARM64_TARGET);
    let has_x86 = rust_target_installed(X86_64_TARGET);

    if require_universal && !(has_arm && has_x86) {
        return Err(format!(
            "UNIVERSAL=1 requires both {ARM64_TARGET} and {X86_64_TARGET} Rust targets \
             (install via `rustup target add {ARM64_TARGET} {X86_64_TARGET}`)"
        ));
    }

    if app.exists() {
        fs::remove_dir_all(&app).map_err(|e| format!("rm {}: {e}", app.display()))?;
    }
    let macos_dir = app.join("Contents/MacOS");
    let res_dir = app.join("Contents/Resources");
    fs::create_dir_all(&macos_dir).map_err(|e| format!("mkdir MacOS: {e}"))?;
    fs::create_dir_all(&res_dir).map_err(|e| format!("mkdir Resources: {e}"))?;

    let exe_dst = macos_dir.join("foenixZones");

    if has_arm && has_x86 {
        println!("==> Building universal Rust release binary ({ARM64_TARGET} + {X86_64_TARGET})");
        for target in [ARM64_TARGET, X86_64_TARGET] {
            run(Command::new("cargo")
                .current_dir(&root)
                .env("MACOSX_DEPLOYMENT_TARGET", MIN_MACOS)
                .args([
                    "build",
                    "--release",
                    "--bin",
                    "foenixzones",
                    "--target",
                    target,
                ]))?;
        }
        let arm_bin = root
            .join("target")
            .join(ARM64_TARGET)
            .join("release/foenixzones");
        let x86_bin = root
            .join("target")
            .join(X86_64_TARGET)
            .join("release/foenixzones");
        run(Command::new("lipo")
            .arg("-create")
            .arg(&arm_bin)
            .arg(&x86_bin)
            .arg("-output")
            .arg(&exe_dst))?;
    } else {
        println!(
            "==> Building native Rust release binary (install {ARM64_TARGET} + {X86_64_TARGET} via rustup for universal)"
        );
        run(Command::new("cargo")
            .current_dir(&root)
            .env("MACOSX_DEPLOYMENT_TARGET", MIN_MACOS)
            .args(["build", "--release", "--bin", "foenixzones"]))?;
        let bin = root.join("target/release/foenixzones");
        fs::copy(&bin, &exe_dst).map_err(|e| format!("copy binary: {e}"))?;
    }

    let mut perms = fs::metadata(&exe_dst)
        .map_err(|e| format!("stat binary: {e}"))?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&exe_dst, perms).map_err(|e| format!("chmod binary: {e}"))?;

    // Verify self-contained linkage: only system frameworks/libraries allowed.
    let otool = run_capture(Command::new("otool").arg("-L").arg(&exe_dst))?;
    let mut bad_deps = Vec::new();
    for line in otool.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.ends_with(':') {
            continue;
        }
        let dep = trimmed.split(" (compatibility").next().unwrap_or("").trim();
        if !(dep.starts_with("/usr/lib/") || dep.starts_with("/System/Library/")) {
            bad_deps.push(dep.to_string());
        }
    }
    if !bad_deps.is_empty() {
        return Err(format!(
            "binary links non-system libraries:\n  {}",
            bad_deps.join("\n  ")
        ));
    }

    // Generate app icon from SVG
    build_icon(&root, &res_dir, &bdir);

    let archs_str = run_capture(Command::new("lipo").arg("-archs").arg(&exe_dst))?;
    let archs: Vec<String> = archs_str
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();

    // Info.plist
    let plist_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>foenixZones</string>
    <key>CFBundleDisplayName</key><string>foenixZones</string>
    <key>CFBundleIdentifier</key><string>com.foenix.Zones</string>
    <key>CFBundleVersion</key><string>{version}</string>
    <key>CFBundleShortVersionString</key><string>{version}</string>
    <key>CFBundleExecutable</key><string>foenixZones</string>
    <key>CFBundleIconFile</key><string>foenixZones</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>LSMinimumSystemVersion</key><string>{MIN_MACOS}</string>
    <key>LSArchitecturePriority</key><array><string>arm64</string><string>x86_64</string></array>
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
"#
    );
    fs::write(app.join("Contents/Info.plist"), plist_xml)
        .map_err(|e| format!("write Info.plist: {e}"))?;

    // Code signing
    let _ = Command::new("xattr").args(["-cr"]).arg(&app).status();
    println!(
        "==> Signing ({})",
        if sign_identity == "-" {
            "ad-hoc"
        } else {
            &sign_identity
        }
    );
    let mut sign = Command::new("codesign");
    sign.args(["--force", "--sign", &sign_identity]);
    if sign_identity == "-" {
        sign.arg("--timestamp=none");
    } else {
        sign.args(["--timestamp", "--options", "runtime", "--entitlements"])
            .arg(root.join("packaging/entitlements.plist"));
    }
    sign.arg(&app);
    run(&mut sign)?;
    run(Command::new("codesign")
        .args(["--verify", "--strict", "--deep"])
        .arg(&app))?;

    let size = run_capture(Command::new("du").args(["-sh"]).arg(&app))
        .ok()
        .and_then(|s| s.split_whitespace().next().map(|v| v.to_string()))
        .unwrap_or_else(|| "?".to_string());

    println!(
        "Built {} ({version}, {}, macOS {MIN_MACOS}+, {size})",
        app.display(),
        archs.join(" ")
    );
    Ok((app, version, archs))
}

fn build_icon(root: &Path, res_dir: &Path, bdir: &Path) {
    let tmp = bdir.join("icon-tmp");
    let _ = fs::remove_dir_all(&tmp);
    if fs::create_dir_all(&tmp).is_err() {
        return;
    }
    let svg = root.join("data/foenixzones.svg");
    let ok = Command::new("qlmanage")
        .args(["-t", "-s", "1024", "-o"])
        .arg(&tmp)
        .arg(&svg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let png = tmp.join("foenixzones.svg.png");
    if ok && png.is_file() {
        let iconset = tmp.join("icon.iconset");
        if fs::create_dir_all(&iconset).is_ok() {
            for s in [16u32, 32, 128, 256, 512] {
                let s2 = s * 2;
                let _ = Command::new("sips")
                    .args(["-z", &s.to_string(), &s.to_string()])
                    .arg(&png)
                    .arg("--out")
                    .arg(iconset.join(format!("icon_{s}x{s}.png")))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let _ = Command::new("sips")
                    .args(["-z", &s2.to_string(), &s2.to_string()])
                    .arg(&png)
                    .arg("--out")
                    .arg(iconset.join(format!("icon_{s}x{s}@2x.png")))
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = Command::new("iconutil")
                .args(["-c", "icns"])
                .arg(&iconset)
                .arg("-o")
                .arg(res_dir.join("foenixZones.icns"))
                .status();
        }
    }
    let _ = fs::remove_dir_all(&tmp);
}

fn notarize(artifact: &Path) -> Result<(), String> {
    let Ok(profile) = env::var("NOTARY_PROFILE") else {
        return Ok(());
    };
    if profile.is_empty() {
        return Ok(());
    }
    let name = artifact
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("artifact");
    println!("==> Notarizing {name}");
    run(Command::new("xcrun")
        .args(["notarytool", "submit"])
        .arg(artifact)
        .args(["--keychain-profile", &profile, "--wait"]))?;
    run(Command::new("xcrun")
        .args(["stapler", "staple"])
        .arg(artifact))?;
    Ok(())
}

fn build_installers() -> Result<(), String> {
    let root = project_root()?;
    let bdir = build_dir();
    let (app, version, archs) = build_app()?;
    let sign_identity = env::var("SIGN_IDENTITY").unwrap_or_default();
    let installer_identity = env::var("INSTALLER_IDENTITY").unwrap_or_default();

    let out = bdir.join("out");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).map_err(|e| format!("mkdir out: {e}"))?;

    // --- DMG
    println!("==> Building DMG");
    let stage = bdir.join("dmg");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| format!("mkdir dmg stage: {e}"))?;
    run(Command::new("ditto")
        .arg(&app)
        .arg(stage.join("foenixZones.app")))?;
    symlink("/Applications", stage.join("Applications"))
        .map_err(|e| format!("symlink /Applications: {e}"))?;
    let out_dmg = out.join("foenixZones.dmg");
    run(Command::new("hdiutil")
        .args([
            "create",
            "-volname",
            &format!("foenixZones {version}"),
            "-srcfolder",
        ])
        .arg(&stage)
        .args(["-fs", "HFS+", "-format", "UDZO", "-ov"])
        .arg(&out_dmg)
        .stdout(Stdio::null()))?;
    if !sign_identity.is_empty() && sign_identity != "-" {
        run(Command::new("codesign")
            .args(["--force", "--sign", &sign_identity, "--timestamp"])
            .arg(&out_dmg))?;
    }
    notarize(&out_dmg)?;
    let _ = fs::remove_dir_all(&stage);

    // --- PKG
    println!("==> Building PKG");
    let pkgroot = bdir.join("pkgroot");
    let _ = fs::remove_dir_all(&pkgroot);
    fs::create_dir_all(pkgroot.join("Applications")).map_err(|e| format!("mkdir pkgroot: {e}"))?;
    run(Command::new("ditto")
        .arg(&app)
        .arg(pkgroot.join("Applications/foenixZones.app")))?;

    let comp_plist = bdir.join("components.plist");
    run(Command::new("pkgbuild")
        .arg("--analyze")
        .arg("--root")
        .arg(&pkgroot)
        .arg(&comp_plist)
        .stdout(Stdio::null()))?;
    let set_ok = Command::new("/usr/libexec/PlistBuddy")
        .args(["-c", "Set :0:BundleIsRelocatable false"])
        .arg(&comp_plist)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !set_ok {
        run(Command::new("/usr/libexec/PlistBuddy")
            .args(["-c", "Add :0:BundleIsRelocatable bool false"])
            .arg(&comp_plist))?;
    }

    let scripts_stage = bdir.join("pkg-scripts");
    let _ = fs::remove_dir_all(&scripts_stage);
    fs::create_dir_all(&scripts_stage).map_err(|e| format!("mkdir pkg-scripts: {e}"))?;
    let preinstall_src = root.join("packaging/pkg-scripts/preinstall");
    let preinstall_dst = scripts_stage.join("preinstall");
    let preinstall_bytes =
        fs::read(&preinstall_src).map_err(|e| format!("read preinstall: {e}"))?;
    fs::write(&preinstall_dst, preinstall_bytes).map_err(|e| format!("write preinstall: {e}"))?;
    fs::set_permissions(&preinstall_dst, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod preinstall: {e}"))?;

    let comp_pkg = bdir.join("component.pkg");
    run(Command::new("pkgbuild")
        .arg("--root")
        .arg(&pkgroot)
        .arg("--component-plist")
        .arg(&comp_plist)
        .args([
            "--identifier",
            "com.foenix.Zones.pkg",
            "--version",
            &version,
            "--install-location",
            "/",
            "--scripts",
        ])
        .arg(&scripts_stage)
        .arg(&comp_pkg)
        .stdout(Stdio::null()))?;
    let _ = fs::remove_dir_all(&scripts_stage);

    let host_archs = archs.join(",");
    let dist_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>foenixZones {version}</title>
    <options customize="never" require-scripts="false" hostArchitectures="{host_archs}"/>
    <domains enable_localSystem="true"/>
    <volume-check>
        <allowed-os-versions><os-version min="{MIN_MACOS}"/></allowed-os-versions>
    </volume-check>
    <choices-outline><line choice="default"/></choices-outline>
    <choice id="default" title="foenixZones"><pkg-ref id="com.foenix.Zones.pkg"/></choice>
    <pkg-ref id="com.foenix.Zones.pkg" version="{version}" onConclusion="none">component.pkg</pkg-ref>
</installer-gui-script>
"#
    );
    let dist_xml_path = bdir.join("distribution.xml");
    fs::write(&dist_xml_path, dist_xml).map_err(|e| format!("write distribution.xml: {e}"))?;

    let out_pkg = out.join("foenixZones.pkg");
    let mut pb = Command::new("productbuild");
    pb.arg("--distribution")
        .arg(&dist_xml_path)
        .arg("--package-path")
        .arg(&bdir);
    if !installer_identity.is_empty() {
        pb.args(["--sign", &installer_identity, "--timestamp"]);
    }
    pb.arg(&out_pkg).stdout(Stdio::null());
    run(&mut pb)?;
    notarize(&out_pkg)?;

    let _ = fs::remove_dir_all(&pkgroot);
    let _ = fs::remove_file(&comp_pkg);
    let _ = fs::remove_file(&comp_plist);
    let _ = fs::remove_file(&dist_xml_path);

    let dmg_dst = root.join(format!("dist/foenixZones-{version}.dmg"));
    let pkg_dst = root.join(format!("dist/foenixZones-{version}.pkg"));
    fs::copy(&out_dmg, &dmg_dst).map_err(|e| format!("copy dmg: {e}"))?;
    fs::copy(&out_pkg, &pkg_dst).map_err(|e| format!("copy pkg: {e}"))?;

    let dmg_sz = run_capture(Command::new("du").arg("-h").arg(&dmg_dst))
        .ok()
        .and_then(|s| s.split_whitespace().next().map(|v| v.to_string()))
        .unwrap_or_else(|| "?".to_string());
    let pkg_sz = run_capture(Command::new("du").arg("-h").arg(&pkg_dst))
        .ok()
        .and_then(|s| s.split_whitespace().next().map(|v| v.to_string()))
        .unwrap_or_else(|| "?".to_string());
    println!(
        "Built {} ({dmg_sz}) and {} ({pkg_sz})",
        dmg_dst.display(),
        pkg_dst.display()
    );
    Ok(())
}

fn install_app() -> Result<(), String> {
    let (app, _, _) = build_app()?;
    let target = PathBuf::from("/Applications/foenixZones.app");
    if target.exists() {
        fs::remove_dir_all(&target).map_err(|e| format!("remove {}: {e}", target.display()))?;
    }
    run(Command::new("ditto").arg(&app).arg(&target))?;
    println!(
        "Installed /Applications/foenixZones.app - open it, then grant Accessibility access when asked."
    );
    Ok(())
}
