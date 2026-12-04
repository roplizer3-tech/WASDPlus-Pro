use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::{Child, Command};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionKind {
    Usb,
    Wifi,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub serial: String,
    pub model: String,
    pub android_version: String,
    pub connection: ConnectionKind,
    pub battery_level: i32,
    pub battery_temp_c: f32,
    pub width: u32,
    pub height: u32,
    pub companion_installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidAppEntry {
    pub package_name: String,
    pub label: String,
    pub system: bool,
    pub icon_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidFileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub permissions: String,
    pub modified: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionMicTestResult {
    pub uid: i32,
    pub permission_granted: bool,
    pub rms: i32,
    pub peak: i32,
    pub samples: i32,
    pub dev_type: i32,
    pub dev_name: String,
    #[serde(default)]
    pub silenced: bool,
    pub error: String,
}

#[derive(Debug, Clone)]
pub struct AdbClient {
    pub adb_path: PathBuf,
}

impl AdbClient {
    pub fn new(custom_path: Option<PathBuf>) -> Self {
        Self {
            adb_path: Self::resolve_adb_path(custom_path),
        }
    }

    pub fn resolve_adb_path(custom_path: Option<PathBuf>) -> PathBuf {
        if let Some(p) = custom_path {
            if p.exists() {
                return p;
            }
        }

        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for candidate in [dir.join("tools").join("adb.exe"), dir.join("adb.exe")] {
                    if candidate.exists() {
                        return candidate;
                    }
                }
            }
        }

        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local_app)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join("adb.exe");
            if p.exists() {
                return p;
            }
        }

        for env_key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
            if let Ok(root) = std::env::var(env_key) {
                let p = PathBuf::from(root).join("platform-tools").join("adb.exe");
                if p.exists() {
                    return p;
                }
            }
        }

        PathBuf::from("adb.exe")
    }

    fn base_command(&self) -> Command {
        let mut cmd = Command::new(&self.adb_path);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }

    pub async fn run(&self, args: &[&str]) -> Result<(i32, String, String)> {
        let out = self
            .base_command()
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .with_context(|| format!("Failed to execute ADB: {}", self.adb_path.display()))?;

        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        ))
    }

    pub fn spawn_shell(&self, serial: &str, shell_command: &str) -> Result<Child> {
        let child = self
            .base_command()
            .args(["-s", serial, "shell", shell_command])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to spawn adb shell on {serial}"))?;
        Ok(child)
    }

    pub async fn push(&self, serial: &str, local: &Path, remote: &str) -> Result<()> {
        if !local.exists() {
            anyhow::bail!("Missing local file for adb push: {}", local.display());
        }
        let local_str = local.to_string_lossy();
        let (code, _, err) = self.run(&["-s", serial, "push", &local_str, remote]).await?;
        if code != 0 {
            anyhow::bail!("adb push failed ({code}): {err}");
        }
        Ok(())
    }

    pub async fn pull(&self, serial: &str, remote: &str, local: &Path) -> Result<()> {
        if let Some(parent) = local.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let local_str = local.to_string_lossy();
        let (code, _, err) = self.run(&["-s", serial, "pull", remote, &local_str]).await?;
        if code != 0 {
            anyhow::bail!("adb pull failed ({code}): {err}");
        }
        Ok(())
    }

    pub async fn forward(&self, serial: &str, local_port: u16, abstract_name: &str) -> Result<()> {
        let local_arg = format!("tcp:{local_port}");
        let remote_arg = format!("localabstract:{abstract_name}");
        let (code, _, err) = self.run(&["-s", serial, "forward", &local_arg, &remote_arg]).await?;
        if code != 0 {
            anyhow::bail!("adb forward failed ({code}): {err}");
        }
        Ok(())
    }

    pub async fn remove_forward(&self, serial: &str, local_port: u16) {
        let local_arg = format!("tcp:{local_port}");
        let _ = self.run(&["-s", serial, "forward", "--remove", &local_arg]).await;
    }

    pub async fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        let (code, stdout, _) = self.run(&["devices", "-l"]).await?;
        if code != 0 {
            return Ok(Vec::new());
        }

        let model_re = Regex::new(r"model:([^\s]+)").unwrap();
        let size_re = Regex::new(r"(\d+)x(\d+)").unwrap();
        let level_re = Regex::new(r"level:\s*(\d+)").unwrap();
        let temp_re = Regex::new(r"temperature:\s*(\d+)").unwrap();

        let mut devices = Vec::new();
        for raw_line in stdout.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with("List of devices") {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 2 || parts[1] != "device" {
                continue;
            }

            let serial = parts[0].to_string();
            let model = model_re
                .captures(line)
                .map(|c| c[1].replace('_', " "))
                .unwrap_or_else(|| serial.clone());
            let connection = if serial.contains(':') {
                ConnectionKind::Wifi
            } else {
                ConnectionKind::Usb
            };

            let (_, ver_out, _) = self.run(&["-s", &serial, "shell", "getprop", "ro.build.version.release"]).await.unwrap_or_default();
            let android_version = ver_out.trim().to_string();

            let (_, wm_out, _) = self.run(&["-s", &serial, "shell", "wm", "size"]).await.unwrap_or_default();
            let (width, height) = size_re
                .captures_iter(&wm_out)
                .last()
                .map(|c| (c[1].parse().unwrap_or(1080), c[2].parse().unwrap_or(2400)))
                .unwrap_or((1080, 2400));

            let (_, bat_out, _) = self.run(&["-s", &serial, "shell", "dumpsys", "battery"]).await.unwrap_or_default();
            let battery_level = level_re
                .captures(&bat_out)
                .and_then(|c| c[1].parse::<i32>().ok())
                .unwrap_or(-1);
            let battery_temp_c = temp_re
                .captures(&bat_out)
                .and_then(|c| c[1].parse::<f32>().ok())
                .map(|t| t / 10.0)
                .unwrap_or(0.0);

            let (_, pkg_out, _) = self
                .run(&["-s", &serial, "shell", "pm", "path", "com.wasdplus.companion"])
                .await
                .unwrap_or_default();
            let companion_installed = pkg_out.contains("package:");

            devices.push(DeviceInfo {
                serial,
                model,
                android_version: if android_version.is_empty() { "?".into() } else { android_version },
                connection,
                battery_level,
                battery_temp_c,
                width,
                height,
                companion_installed,
            });
        }

        Ok(devices)
    }

    pub async fn enable_wifi_adb(&self, usb_serial: &str) -> Result<String> {
        let (_, ip_out, _) = self
            .run(&["-s", usb_serial, "shell", "ip route | awk '{for(i=1;i<=NF;i++) if($i==\"src\") print $(i+1)}' | head -n 1"])
            .await?;
        let mut ip = ip_out.split_whitespace().next().unwrap_or("").trim().to_string();
        if ip.is_empty() {
            let (_, addr_out, _) = self.run(&["-s", usb_serial, "shell", "ip addr show wlan0"]).await?;
            let inet_re = Regex::new(r"inet\s+(\d+\.\d+\.\d+\.\d+)").unwrap();
            if let Some(cap) = inet_re.captures(&addr_out) {
                ip = cap[1].to_string();
            }
        }
        if ip.is_empty() {
            anyhow::bail!("Could not determine Wi-Fi IP address on phone.");
        }

        let (code, _, err) = self.run(&["-s", usb_serial, "tcpip", "5555"]).await?;
        if code != 0 {
            anyhow::bail!("adb tcpip 5555 failed: {err}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        let endpoint = format!("{ip}:5555");
        let (c2, out2, err2) = self.run(&["connect", &endpoint]).await?;
        if c2 != 0 && !out2.to_lowercase().contains("connected") {
            anyhow::bail!("adb connect {endpoint} failed: {out2} {err2}");
        }
        Ok(endpoint)
    }

    pub async fn pair_wireless_debugging(&self, address: &str, code: &str) -> Result<String> {
        let (c, out, err) = self.run(&["pair", address.trim(), code.trim()]).await?;
        if c != 0 && !out.to_lowercase().contains("successfully paired") {
            anyhow::bail!("adb pair failed: {out} {err}");
        }
        Ok(out.trim().to_string())
    }

    pub async fn connect_wifi(&self, address: &str) -> Result<String> {
        let (c, out, err) = self.run(&["connect", address.trim()]).await?;
        if c != 0 && !out.to_lowercase().contains("connected") {
            anyhow::bail!("adb connect failed: {out} {err}");
        }
        Ok(out.trim().to_string())
    }

    pub async fn install_apk(&self, serial: &str, apk_path: &Path) -> Result<String> {
        let p = apk_path.to_string_lossy();
        let (mut code, mut out, mut err) = self.run(&["-s", serial, "install", "-r", "-g", &p]).await?;
        let is_companion = apk_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains("wasd-companion"));

        if code != 0 && is_companion && format!("{out} {err}").contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
            let _ = self.run(&["-s", serial, "uninstall", "com.wasdplus.companion"]).await;
            (code, out, err) = self.run(&["-s", serial, "install", "-r", "-g", &p]).await?;
        }

        if code != 0 {
            anyhow::bail!("APK install failed: {err} {out}");
        }

        if is_companion {
            let _ = self
                .run(&["-s", serial, "shell", "pm grant com.wasdplus.companion android.permission.RECORD_AUDIO"])
                .await;
        }
        Ok(out.trim().to_string())
    }

    pub async fn ensure_companion_installed(&self, serial: &str, apk_path: &Path) -> Result<()> {
        let _ = self.ensure_companion_version(serial, apk_path, 5).await?;
        Ok(())
    }

    pub async fn ensure_companion_version(&self, serial: &str, apk_path: &Path, min_version_code: i32) -> Result<bool> {
        if !apk_path.exists() {
            return Ok(false);
        }
        let (_, pkg_out, _) = self
            .run(&["-s", serial, "shell", "dumpsys package com.wasdplus.companion | grep versionCode"])
            .await
            .unwrap_or_default();
        let ver_re = Regex::new(r"versionCode=(\d+)").unwrap();
        let installed_ver = ver_re
            .captures(&pkg_out)
            .and_then(|c| c[1].parse::<i32>().ok())
            .unwrap_or(0);

        if installed_ver >= min_version_code {
            let _ = self
                .run(&["-s", serial, "shell", "pm grant com.wasdplus.companion android.permission.RECORD_AUDIO"])
                .await;
            return Ok(false);
        }

        self.install_apk(serial, apk_path).await?;
        Ok(true)
    }

    pub async fn get_foreground_package(&self, serial: &str) -> Result<Option<String>> {
        let (_, out, _) = self
            .run(&["-s", serial, "shell", "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'"])
            .await?;
        let pkg_re = Regex::new(r"([a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_]+)+)/").unwrap();
        for line in out.lines().rev() {
            if let Some(cap) = pkg_re.captures(line) {
                let pkg = cap[1].to_string();
                if pkg != "com.android.systemui" && pkg != "com.wasdplus.companion" {
                    return Ok(Some(pkg));
                }
            }
        }
        Ok(None)
    }

    pub async fn set_phone_brightness_dim(&self, serial: &str, dim: bool) -> Result<()> {
        if dim {
            let _ = self
                .run(&["-s", serial, "shell", "settings put system screen_brightness_mode 0"])
                .await;
            let _ = self
                .run(&["-s", serial, "shell", "settings put system screen_brightness 1"])
                .await;
        } else {
            let _ = self
                .run(&["-s", serial, "shell", "settings put system screen_brightness 140"])
                .await;
        }
        Ok(())
    }

    pub async fn set_phone_dnd(&self, serial: &str, enabled: bool) -> Result<()> {
        let val = if enabled { "priority" } else { "off" };
        let cmd = format!("cmd notification set_dnd {val}");
        let _ = self.run(&["-s", serial, "shell", &cmd]).await;
        Ok(())
    }

    pub async fn list_installed_apps(&self, serial: &str, apk_path: Option<&Path>) -> Result<Vec<AndroidAppEntry>> {
        if let Some(apk) = apk_path {
            if apk.exists() {
                let _ = self.ensure_companion_installed(serial, apk).await;
                let _ = self
                    .run(&[
                        "-s",
                        serial,
                        "shell",
                        "am broadcast -n com.wasdplus.companion/.CompanionReceiver -a com.wasdplus.companion.ACTION_CMD --es cmd list_apps",
                    ])
                    .await;
                tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                let (c, json_out, _) = self
                    .run(&["-s", serial, "shell", "cat /sdcard/Android/data/com.wasdplus.companion/files/apps.json"])
                    .await?;
                if c == 0 {
                    if let Ok(parsed) = serde_json::from_str::<Vec<AndroidAppEntry>>(&json_out) {
                        if !parsed.is_empty() {
                            return Ok(parsed);
                        }
                    }
                }
            }
        }

        // Fallback via pm list packages -3
        let (_, pkg_out, _) = self.run(&["-s", serial, "shell", "pm", "list", "packages", "-3"]).await?;
        let mut fallback = Vec::new();
        for line in pkg_out.lines() {
            if let Some(pkg) = line.trim().strip_prefix("package:") {
                let label = pkg.rsplit('.').next().unwrap_or(pkg).to_string();
                fallback.push(AndroidAppEntry {
                    package_name: pkg.to_string(),
                    label,
                    system: false,
                    icon_base64: String::new(),
                });
            }
        }
        Ok(fallback)
    }

    pub async fn run_companion_mic_test(&self, serial: &str, apk_path: &Path) -> Result<CompanionMicTestResult> {
        self.ensure_companion_installed(serial, apk_path).await?;
        let _ = self
            .run(&[
                "-s",
                serial,
                "shell",
                "rm -f /sdcard/Android/data/com.wasdplus.companion/files/mic_test.json",
            ])
            .await;

        self.run(&[
            "-s",
            serial,
            "shell",
            "am start -n com.wasdplus.companion/.MainActivity --es cmd mic_test_fg --ez auto_finish true",
        ])
        .await?;

        for _ in 0..18 {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            let (c, json_out, _) = self
                .run(&["-s", serial, "shell", "cat /sdcard/Android/data/com.wasdplus.companion/files/mic_test.json"])
                .await?;
            if c == 0 && json_out.trim().starts_with('{') {
                let parsed: CompanionMicTestResult = serde_json::from_str(&json_out)
                    .context("Failed to parse mic_test.json from Companion APK")?;
                return Ok(parsed);
            }
        }

        anyhow::bail!("Timed out waiting for Companion APK mic_test.json result")
    }

    pub async fn launch_app(&self, serial: &str, package_name: &str) -> Result<()> {
        let cmd = format!("monkey -p {package_name} -c android.intent.category.LAUNCHER 1");
        let (code, _, err) = self.run(&["-s", serial, "shell", &cmd]).await?;
        if code != 0 {
            anyhow::bail!("Failed launching {package_name}: {err}");
        }
        Ok(())
    }

    pub async fn list_dir(&self, serial: &str, remote_dir: &str) -> Result<Vec<AndroidFileEntry>> {
        let escaped = remote_dir.replace('"', "\\\"");
        let cmd = format!("ls -la \"{escaped}\"");
        let (code, stdout, err) = self.run(&["-s", serial, "shell", &cmd]).await?;
        if code != 0 {
            anyhow::bail!("ls failed: {err}");
        }

        let mut entries = Vec::new();
        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("total ") {
                continue;
            }
            let parts: Vec<&str> = trimmed.splitn(8, char::is_whitespace).filter(|s| !s.is_empty()).collect();
            if parts.len() < 6 {
                continue;
            }
            let perms = parts[0];
            let is_dir = perms.starts_with('d') || perms.starts_with('l');
            let (size, modified, name) = if parts.len() >= 8 {
                (
                    parts[4].parse::<u64>().unwrap_or(0),
                    format!("{} {}", parts[5], parts[6]),
                    parts[7..].join(" "),
                )
            } else {
                (0, String::new(), parts[parts.len() - 1].to_string())
            };

            let clean_name = name.split(" -> ").next().unwrap_or(&name).trim().to_string();
            if clean_name == "." || clean_name == ".." {
                continue;
            }
            let full_path = if remote_dir.ends_with('/') {
                format!("{remote_dir}{clean_name}")
            } else {
                format!("{remote_dir}/{clean_name}")
            };

            entries.push(AndroidFileEntry {
                name: clean_name,
                path: full_path,
                is_dir,
                size,
                permissions: perms.to_string(),
                modified,
            });
        }

        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(entries)
    }

    pub async fn delete_path(&self, serial: &str, remote_path: &str) -> Result<()> {
        let escaped = remote_path.replace('"', "\\\"");
        let cmd = format!("rm -rf \"{escaped}\"");
        let (code, _, err) = self.run(&["-s", serial, "shell", &cmd]).await?;
        if code != 0 {
            anyhow::bail!("Delete failed: {err}");
        }
        Ok(())
    }
}
