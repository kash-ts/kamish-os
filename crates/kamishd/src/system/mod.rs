pub mod updater;

use crate::events::EventBus;
use serde::Serialize;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use sysinfo::{Disks, System};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

pub const THROTTLE_TEMP_C: f32 = 80.0;
pub const WARNING_TEMP_C: f32 = 70.0;

#[derive(Debug, Clone, Serialize)]
pub struct HardwareStatus {
    pub model: String,
    pub hostname: String,
    pub local_url: String,
    pub os_name: String,
    pub kernel: String,
    pub arch: String,
    pub cpu_count: usize,
    pub cpu_temp_c: Option<f32>,
    pub cpu_freq_mhz: Option<u64>,
    pub throttled: bool,
    pub memory_total_bytes: u64,
    pub memory_used_bytes: u64,
    pub storage_total_bytes: u64,
    pub storage_used_bytes: u64,
    pub uptime_secs: u64,
    pub npu_available: bool,
    pub npu_device: Option<String>,
    pub respeaker_detected: bool,
    pub audio_cards: Vec<String>,
    pub led_available: bool,
}

pub fn read_cpu_temperature() -> Option<f32> {
    let entries = fs::read_dir("/sys/class/thermal").ok()?;
    let mut best: Option<f32> = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(entry.path().join("temp")) {
            if let Ok(val) = raw.trim().parse::<f32>() {
                let c = if val > 1000.0 { val / 1000.0 } else { val };
                if (0.0..150.0).contains(&c) {
                    best = Some(best.map_or(c, |b| b.max(c)));
                }
            }
        }
    }
    best
}

pub fn read_cpu_freq_mhz() -> Option<u64> {
    // Prefer big core (cpu6) if available, fallback to cpu0
    for cpu in ["cpu6", "cpu0"] {
        let p = format!("/sys/devices/system/cpu/{cpu}/cpufreq/scaling_cur_freq");
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(khz) = raw.trim().parse::<u64>() {
                return Some(khz / 1000);
            }
        }
    }
    None
}

pub fn detect_board_model() -> String {
    if let Ok(m) = fs::read_to_string("/proc/device-tree/model") {
        let trimmed = m.trim_end_matches('\0').trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "Unknown Linux Host".to_string()
}

pub fn parse_asound_cards() -> Vec<String> {
    let Ok(content) = fs::read_to_string("/proc/asound/cards") else {
        return Vec::new();
    };
    content
        .lines()
        .filter(|l| {
            l.trim_start()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        })
        .map(|l| l.trim().to_string())
        .collect()
}

pub fn detect_respeaker(cards: &[String]) -> bool {
    cards.iter().any(|c| {
        let low = c.to_lowercase();
        low.contains("respeaker") || low.contains("xvf3800") || low.contains("seeed")
    })
}

pub fn detect_npu() -> Option<String> {
    for path in ["/dev/vipcore", "/dev/npu", "/dev/galcore"] {
        if Path::new(path).exists() {
            return Some(path.to_string());
        }
    }
    None
}

pub fn collect_hardware_status() -> HardwareStatus {
    let mut sys = System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_memory(sysinfo::MemoryRefreshKind::everything()),
    );
    sys.refresh_memory();

    let disks = Disks::new_with_refreshed_list();
    let (storage_total_bytes, storage_used_bytes) = disks
        .list()
        .iter()
        .find(|d| d.mount_point() == Path::new("/"))
        .map(|d| {
            (
                d.total_space(),
                d.total_space().saturating_sub(d.available_space()),
            )
        })
        .unwrap_or((0, 0));

    let hostname = System::host_name().unwrap_or_else(|| "kamish".to_string());
    let local_url = format!("http://{}.local", hostname.to_lowercase());
    let cpu_temp_c = read_cpu_temperature();
    let throttled = cpu_temp_c.is_some_and(|t| t >= THROTTLE_TEMP_C);
    let audio_cards = parse_asound_cards();
    let respeaker_detected = detect_respeaker(&audio_cards);
    let npu_device = detect_npu();

    HardwareStatus {
        model: detect_board_model(),
        hostname,
        local_url,
        os_name: System::long_os_version().unwrap_or_else(|| "Linux".to_string()),
        kernel: System::kernel_version().unwrap_or_else(|| "Unknown".to_string()),
        arch: System::cpu_arch(),
        cpu_count: sys.cpus().len(),
        cpu_temp_c,
        cpu_freq_mhz: read_cpu_freq_mhz(),
        throttled,
        memory_total_bytes: sys.total_memory(),
        memory_used_bytes: sys.used_memory(),
        storage_total_bytes,
        storage_used_bytes,
        uptime_secs: System::uptime(),
        npu_available: npu_device.is_some(),
        npu_device,
        respeaker_detected,
        audio_cards,
        led_available: find_led_path().is_some(),
    }
}

// -----------------------------------------------------------------------------
// Diagnostic Status LED Controller (/sys/class/leds/)
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedPattern {
    Booting,
    SetupAp,
    Ready,
    Listening,
    Error,
}

fn find_led_path() -> Option<PathBuf> {
    let dir = Path::new("/sys/class/leds");
    let entries = fs::read_dir(dir).ok()?;
    let mut first_any = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.contains("status") || name.contains("green") || name.contains("act") {
            return Some(entry.path());
        }
        if first_any.is_none() {
            first_any = Some(entry.path());
        }
    }
    first_any
}

pub struct LedController {
    path: Option<PathBuf>,
    pattern: Arc<RwLock<LedPattern>>,
}

impl Default for LedController {
    fn default() -> Self {
        Self::new()
    }
}

impl LedController {
    pub fn new() -> Self {
        let path = find_led_path();
        if let Some(ref p) = path {
            let _ = fs::write(p.join("trigger"), "none\n");
            info!("LED controller attached to {}", p.display());
        }
        Self {
            path,
            pattern: Arc::new(RwLock::new(LedPattern::Booting)),
        }
    }

    pub async fn set_pattern(&self, p: LedPattern) {
        *self.pattern.write().await = p;
    }

    fn set_brightness(&self, on: bool) {
        if let Some(ref p) = self.path {
            let _ = fs::write(p.join("brightness"), if on { "1\n" } else { "0\n" });
        }
    }

    pub fn spawn_worker(self: Arc<Self>, cancel: CancellationToken) {
        if self.path.is_none() {
            debug!("No sysfs LED found; LED worker skipped");
            return;
        }
        tokio::spawn(async move {
            loop {
                if cancel.is_cancelled() {
                    break;
                }
                let pat = *self.pattern.read().await;
                let (on_ms, off_ms) = match pat {
                    LedPattern::Ready => {
                        self.set_brightness(true);
                        tokio::select! {
                            _ = cancel.cancelled() => break,
                            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                        }
                        continue;
                    }
                    LedPattern::Booting => (100, 100),
                    LedPattern::SetupAp => (500, 500),
                    LedPattern::Listening => (120, 120),
                    LedPattern::Error => (50, 50),
                };

                self.set_brightness(true);
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(on_ms)) => {}
                }
                self.set_brightness(false);
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(off_ms)) => {}
                }
            }
            self.set_brightness(false);
        });
    }
}

// -----------------------------------------------------------------------------
// Hardware Monitor & Power Button
// -----------------------------------------------------------------------------

pub fn spawn_thermal_monitor(events: EventBus, led: Arc<LedController>, cancel: CancellationToken) {
    tokio::spawn(async move {
        let mut was_throttled = false;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
            }
            if let Some(temp) = read_cpu_temperature() {
                let throttled = temp >= THROTTLE_TEMP_C;
                if throttled && !was_throttled {
                    warn!("CPU thermal throttling detected: {temp:.1}C");
                    led.set_pattern(LedPattern::Error).await;
                    events.emit(
                        "hardware_warning",
                        json!({ "cpu_temp_c": temp, "throttled": true }),
                    );
                } else if !throttled && was_throttled {
                    led.set_pattern(LedPattern::Ready).await;
                }
                was_throttled = throttled;
            }
        }
    });
}

#[cfg(target_os = "linux")]
pub fn find_power_button_device() -> Option<PathBuf> {
    let content = fs::read_to_string("/proc/bus/input/devices").ok()?;
    let mut name = String::new();
    for line in content.lines() {
        let t = line.trim();
        if let Some(n) = t.strip_prefix("N: Name=") {
            name = n.replace('"', "").to_lowercase();
        } else if let Some(h) = t.strip_prefix("H: Handlers=") {
            if name.contains("pek") || name.contains("power") || name.contains("gpio-keys") {
                for part in h.split_whitespace() {
                    if part.starts_with("event") {
                        let p = PathBuf::from(format!("/dev/input/{part}"));
                        if p.exists() {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn spawn_power_button_monitor(events: EventBus, cancel: CancellationToken) {
    #[cfg(target_os = "linux")]
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        const EV_KEY: u16 = 1;
        const KEY_POWER: u16 = 116;

        let Some(dev_path) = find_power_button_device() else {
            debug!("No hardware power button event device found");
            return;
        };
        info!("Power button monitor attached to {}", dev_path.display());

        let Ok(mut file) = tokio::fs::File::open(&dev_path).await else {
            warn!("Cannot open {} for power button events", dev_path.display());
            return;
        };

        let mut buf = [0u8; 24];
        let mut clicks = 0u32;
        let mut press_at: Option<tokio::time::Instant> = None;
        let window = tokio::time::sleep(Duration::from_secs(86400));
        tokio::pin!(window);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                res = file.read_exact(&mut buf) => {
                    if res.is_err() {
                        break;
                    }
                    let ev_type = u16::from_ne_bytes([buf[16], buf[17]]);
                    let ev_code = u16::from_ne_bytes([buf[18], buf[19]]);
                    let ev_val = i32::from_ne_bytes([buf[20], buf[21], buf[22], buf[23]]);
                    if ev_type == EV_KEY && ev_code == KEY_POWER {
                        if ev_val == 1 {
                            press_at = Some(tokio::time::Instant::now());
                        } else if ev_val == 0 {
                            if let Some(start) = press_at.take() {
                                if start.elapsed() < Duration::from_millis(600) {
                                    clicks += 1;
                                    window.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(700));
                                }
                            }
                        }
                    }
                }
                _ = &mut window, if clicks > 0 => {
                    let count = clicks;
                    clicks = 0;
                    window.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(86400));
                    match count {
                        1 => {
                            info!("Power button: 1 click -> graceful poweroff");
                            events.emit("power_button", json!({ "action": "shutdown", "clicks": 1 }));
                            let _ = tokio::process::Command::new("systemctl").arg("poweroff").status().await;
                        }
                        2 => {
                            events.emit("power_button", json!({ "action": "toggle_mute", "clicks": 2 }));
                        }
                        _ => {
                            info!("Power button: 3+ clicks -> reboot");
                            events.emit("power_button", json!({ "action": "reboot", "clicks": count }));
                            let _ = tokio::process::Command::new("systemctl").arg("reboot").status().await;
                        }
                    }
                }
            }
        }
    });
    #[cfg(not(target_os = "linux"))]
    let _ = (events, cancel);
}

#[derive(Debug, Clone, Serialize)]
pub struct SystemTimeInfo {
    pub local_time: String,
    pub timezone: String,
    pub ntp_enabled: bool,
    pub synchronized: bool,
}

pub async fn get_system_time() -> SystemTimeInfo {
    let local_time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let mut timezone = "UTC".to_string();
    let mut ntp_enabled = true;
    let mut synchronized = false;

    if let Ok(out) = tokio::process::Command::new("timedatectl")
        .args(["show", "--property=Timezone,NTP,NTPSynchronized"])
        .output()
        .await
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if let Some(v) = line.strip_prefix("Timezone=") {
                    if !v.trim().is_empty() {
                        timezone = v.trim().to_string();
                    }
                } else if let Some(v) = line.strip_prefix("NTP=") {
                    ntp_enabled = v.trim() == "yes";
                } else if let Some(v) = line.strip_prefix("NTPSynchronized=") {
                    synchronized = v.trim() == "yes";
                }
            }
        }
    }

    SystemTimeInfo {
        local_time,
        timezone,
        ntp_enabled,
        synchronized,
    }
}

pub async fn set_system_time(
    timezone: Option<&str>,
    ntp_enabled: Option<bool>,
) -> Result<SystemTimeInfo, String> {
    if let Some(tz) = timezone.map(str::trim).filter(|s| !s.is_empty()) {
        let out = tokio::process::Command::new("timedatectl")
            .args(["set-timezone", tz])
            .output()
            .await
            .map_err(|e| format!("timedatectl недоступен: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("Ошибка установки часового пояса: {err}"));
        }
    }

    if let Some(ntp) = ntp_enabled {
        let arg = if ntp { "true" } else { "false" };
        let out = tokio::process::Command::new("timedatectl")
            .args(["set-ntp", arg])
            .output()
            .await
            .map_err(|e| format!("timedatectl недоступен: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("Ошибка переключения NTP: {err}"));
        }
    }

    Ok(get_system_time().await)
}

pub async fn get_system_logs(lines: usize, since: Option<&str>) -> Vec<String> {
    let n = lines.clamp(1, 1000).to_string();
    let mut cmd = tokio::process::Command::new("journalctl");
    cmd.args(["-u", "kamishd", "-n", &n, "--no-pager", "-o", "short-iso"]);
    if let Some(s) = since.filter(|v| !v.trim().is_empty()) {
        cmd.args(["--since", s]);
    }
    let Ok(out) = cmd.output().await else {
        return vec!["journalctl недоступен на этой платформе".to_string()];
    };

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return vec![format!("Ошибка чтения журнала: {err}")];
    }

    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(ToString::to_string)
        .collect()
}

pub async fn export_all_system_logs(since: Option<&str>) -> String {
    let mut cmd = tokio::process::Command::new("journalctl");
    cmd.args(["-u", "kamishd", "--no-pager", "-o", "short-iso"]);
    if let Some(s) = since.filter(|v| !v.trim().is_empty()) {
        cmd.args(["--since", s]);
    }
    let Ok(out) = cmd.output().await else {
        return "journalctl недоступен на этой платформе\n".to_string();
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return format!("Ошибка чтения журнала: {err}\n");
    }
    String::from_utf8_lossy(&out.stdout).into_owned()
}

type LogReloader = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

static LOG_RELOADER: std::sync::OnceLock<LogReloader> = std::sync::OnceLock::new();

pub fn register_log_reloader<F>(f: F)
where
    F: Fn(&str) -> Result<(), String> + Send + Sync + 'static,
{
    let _ = LOG_RELOADER.set(Box::new(f));
}

pub fn normalize_log_level(level: &str) -> Result<&'static str, String> {
    match level.trim().to_lowercase().as_str() {
        "info" => Ok("info"),
        "warn" | "warning" => Ok("warn"),
        "debug" => Ok("debug"),
        _ => Err("Допустимые уровни: info, warn, debug".into()),
    }
}

pub fn apply_log_level(level: &str) -> Result<&'static str, String> {
    let norm = normalize_log_level(level)?;
    let spec = match norm {
        "warn" => "kamishd=warn,tower_http=warn",
        "debug" => "kamishd=debug,tower_http=info",
        _ => "kamishd=info,tower_http=warn",
    };
    if let Some(reloader) = LOG_RELOADER.get() {
        reloader(spec)?;
    }
    Ok(norm)
}
