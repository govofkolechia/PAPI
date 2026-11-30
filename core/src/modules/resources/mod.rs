pub mod monitor;
pub mod network;

use network::NetworkMonitor;
use std::fs;
use std::path::Path;

/// One snapshot of system resource usage.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceSnapshot {
    pub total_ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub used_ram_bytes: u64,
    pub cpu_usage_percent: Option<f32>,
    pub internet_available: bool,
    pub background_learning_allowed: bool,
}

/// CPU counters read from /proc/stat.
#[derive(Debug, Clone, Copy)]
struct CpuCounters {
    total: u64,
    idle: u64,
}

/// Monitors system resources and controls background workload permission.
#[derive(Debug)]
pub struct ResourceManager {
    min_available_ram_bytes: u64,
    resume_available_ram_bytes: u64,
    background_learning_allowed: bool,
    ram_allows_background: bool,
    internet_available: bool,
    network_monitor: NetworkMonitor,
    previous_cpu: Option<CpuCounters>,
}

impl Default for ResourceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceManager {
    /// Create a resource manager with a 4 GiB RAM reserve.
    pub fn new() -> Self {
        const GIB: u64 = 1024 * 1024 * 1024;

        Self {
            min_available_ram_bytes: 4 * GIB,
            // Resume only after memory recovers above 4.5 GiB.
            resume_available_ram_bytes: 4 * GIB + 512 * 1024 * 1024,
            background_learning_allowed: false,
            ram_allows_background: false,
            internet_available: false,
            network_monitor: NetworkMonitor::new(),
            previous_cpu: None,
        }
    }

    /// Configure the minimum available RAM reserve.
    ///
    /// Background work resumes only after available RAM reaches
    /// the reserve plus a 512 MiB safety margin.
    pub fn set_ram_reserve(&mut self, bytes: u64) {
        self.min_available_ram_bytes = bytes;
        self.resume_available_ram_bytes = bytes.saturating_add(512 * 1024 * 1024);
    }

    /// Check whether background learning is currently permitted.
    pub fn background_learning_allowed(&self) -> bool {
        self.background_learning_allowed
    }

    /// Update the RAM side of the background-work policy.
    pub fn update_background_policy(&mut self, available_ram_bytes: u64) {
        if available_ram_bytes <= self.min_available_ram_bytes {
            self.ram_allows_background = false;
        } else if available_ram_bytes > self.resume_available_ram_bytes {
            self.ram_allows_background = true;
        }

        self.refresh_background_permission();
    }

    /// Probe internet connectivity and update the combined background policy.
    ///
    /// This performs a short network request, so callers should not run it
    /// on the interactive rendering path.
    pub fn refresh_network_status(&mut self) -> bool {
        self.internet_available = self.network_monitor.is_internet_available();
        self.refresh_background_permission();
        self.internet_available
    }

    /// Apply a snapshot produced by an independent resource-monitor thread.
    ///
    /// Re-evaluates the local RAM hysteresis policy instead of trusting the
    /// snapshot's derived permission flag.
    pub fn apply_snapshot(&mut self, snapshot: &ResourceSnapshot) {
        self.internet_available = snapshot.internet_available;
        self.update_background_policy(snapshot.available_ram_bytes);
    }

    /// Whether the most recent connectivity probe found internet access.
    pub fn internet_available(&self) -> bool {
        self.internet_available
    }

    fn refresh_background_permission(&mut self) {
        self.background_learning_allowed =
            self.ram_allows_background && self.internet_available;
    }

    /// Read current Linux system resource usage.
    pub fn sample(&mut self) -> Result<ResourceSnapshot, String> {
        let memory = read_memory_info("/proc/meminfo")?;
        let cpu = read_cpu_counters("/proc/stat")?;

        let cpu_usage_percent = self
            .previous_cpu
            .and_then(|previous| calculate_cpu_usage(previous, cpu));

        self.previous_cpu = Some(cpu);

        self.update_background_policy(memory.available);

        Ok(ResourceSnapshot {
            total_ram_bytes: memory.total,
            available_ram_bytes: memory.available,
            used_ram_bytes: memory.total.saturating_sub(memory.available),
            cpu_usage_percent,
            internet_available: self.internet_available,
            background_learning_allowed: self.background_learning_allowed,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct MemoryInfo {
    total: u64,
    available: u64,
}

fn read_memory_info(path: impl AsRef<Path>) -> Result<MemoryInfo, String> {
    let contents = fs::read_to_string(path)
        .map_err(|e| format!("Could not read system memory information: {e}"))?;

    parse_memory_info(&contents)
}

fn parse_memory_info(contents: &str) -> Result<MemoryInfo, String> {
    let mut total_kb = None;
    let mut available_kb = None;

    for line in contents.lines() {
        let mut fields = line.split_whitespace();

        match fields.next() {
            Some("MemTotal:") => {
                total_kb = fields.next().and_then(|v| v.parse::<u64>().ok());
            }
            Some("MemAvailable:") => {
                available_kb = fields.next().and_then(|v| v.parse::<u64>().ok());
            }
            _ => {}
        }
    }

    let total = total_kb.ok_or_else(|| "MemTotal is missing or invalid.".to_string())?;

    let available =
        available_kb.ok_or_else(|| "MemAvailable is missing or invalid.".to_string())?;

    Ok(MemoryInfo {
        total: total.saturating_mul(1024),
        available: available.saturating_mul(1024),
    })
}

fn read_cpu_counters(path: impl AsRef<Path>) -> Result<CpuCounters, String> {
    let contents =
        fs::read_to_string(path).map_err(|e| format!("Could not read CPU information: {e}"))?;

    let line = contents
        .lines()
        .find(|line| line.starts_with("cpu "))
        .ok_or_else(|| "Aggregate CPU statistics are missing.".to_string())?;

    parse_cpu_line(line)
}

fn parse_cpu_line(line: &str) -> Result<CpuCounters, String> {
    let values = line
        .split_whitespace()
        .skip(1)
        .map(|value| {
            value
                .parse::<u64>()
                .map_err(|e| format!("Invalid CPU counter: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;

    if values.len() < 4 {
        return Err("Insufficient CPU statistics.".into());
    }

    let total = values.iter().copied().sum();
    let idle = values[3].saturating_add(values.get(4).copied().unwrap_or(0));

    Ok(CpuCounters { total, idle })
}

fn calculate_cpu_usage(previous: CpuCounters, current: CpuCounters) -> Option<f32> {
    let total_delta = current.total.checked_sub(previous.total)?;
    let idle_delta = current.idle.checked_sub(previous.idle)?;

    if total_delta == 0 {
        return None;
    }

    let busy_delta = total_delta.saturating_sub(idle_delta);

    Some((busy_delta as f64 / total_delta as f64 * 100.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_memory_information() {
        let contents = "\
MemTotal:       16384000 kB
MemFree:         4000000 kB
MemAvailable:   12000000 kB
";

        let memory = parse_memory_info(contents).unwrap();

        assert_eq!(memory.total, 16384000 * 1024);
        assert_eq!(memory.available, 12000000 * 1024);
    }

    #[test]
    fn rejects_missing_memory_information() {
        assert!(parse_memory_info("MemFree: 1000 kB").is_err());
    }

    #[test]
    fn parses_cpu_counters() {
        let cpu = parse_cpu_line("cpu 100 20 30 400 10 5 5 0 0 0").unwrap();

        assert_eq!(cpu.total, 570);
        assert_eq!(cpu.idle, 410);
    }

    #[test]
    fn calculates_cpu_usage() {
        let previous = CpuCounters {
            total: 100,
            idle: 70,
        };

        let current = CpuCounters {
            total: 200,
            idle: 120,
        };

        assert_eq!(calculate_cpu_usage(previous, current), Some(50.0));
    }

    #[test]
    fn applies_monitor_snapshot_and_recomputes_background_permission() {
        let mut manager = ResourceManager::new();
        let snapshot = ResourceSnapshot {
            total_ram_bytes: 16 * 1024 * 1024 * 1024,
            available_ram_bytes: 5 * 1024 * 1024 * 1024,
            used_ram_bytes: 11 * 1024 * 1024 * 1024,
            cpu_usage_percent: Some(10.0),
            internet_available: true,
            // The manager must derive this value from its own thresholds.
            background_learning_allowed: false,
        };

        manager.apply_snapshot(&snapshot);
        assert!(manager.background_learning_allowed());

        let low_memory = ResourceSnapshot {
            available_ram_bytes: 4 * 1024 * 1024 * 1024,
            ..snapshot
        };
        manager.apply_snapshot(&low_memory);
        assert!(!manager.background_learning_allowed());
    }

    #[test]
    fn background_learning_starts_paused() {
        let manager = ResourceManager::new();
        assert!(!manager.background_learning_allowed());
    }

    #[test]
    fn pauses_background_learning_at_reserve() {
        let mut manager = ResourceManager::new();

        manager.update_background_policy(4 * 1024 * 1024 * 1024);

        assert!(!manager.background_learning_allowed());
    }

    #[test]
    fn pauses_background_learning_below_reserve() {
        let mut manager = ResourceManager::new();

        manager.update_background_policy(3 * 1024 * 1024 * 1024);

        assert!(!manager.background_learning_allowed());
    }

    #[test]
    fn background_learning_requires_internet_and_sufficient_ram() {
        let mut manager = ResourceManager::new();

        manager.update_background_policy(5 * 1024 * 1024 * 1024);
        assert!(!manager.background_learning_allowed());

        manager.internet_available = true;
        manager.refresh_background_permission();
        assert!(manager.background_learning_allowed());

        manager.internet_available = false;
        manager.refresh_background_permission();
        assert!(!manager.background_learning_allowed());
    }

    #[test]
    fn losing_ram_reserve_pauses_background_learning_even_when_online() {
        let mut manager = ResourceManager::new();

        manager.internet_available = true;
        manager.update_background_policy(5 * 1024 * 1024 * 1024);
        assert!(manager.background_learning_allowed());

        manager.update_background_policy(4 * 1024 * 1024 * 1024);
        assert!(!manager.background_learning_allowed());
    }

    #[test]
    fn resumes_background_learning_after_memory_recovers() {
        let mut manager = ResourceManager::new();

        manager.internet_available = true;
        manager.refresh_background_permission();

        manager.update_background_policy(3 * 1024 * 1024 * 1024);
        assert!(!manager.background_learning_allowed());

        // 4.25 GiB is above the reserve, but below the resume threshold.
        manager.update_background_policy(4 * 1024 * 1024 * 1024 + 256 * 1024 * 1024);
        assert!(!manager.background_learning_allowed());

        // Exactly 4.5 GiB is still paused; recovery must be strictly above it.
        manager.update_background_policy(4 * 1024 * 1024 * 1024 + 512 * 1024 * 1024);
        assert!(!manager.background_learning_allowed());

        manager.update_background_policy(4 * 1024 * 1024 * 1024 + 512 * 1024 * 1024 + 1);
        assert!(manager.background_learning_allowed());
    }
}
