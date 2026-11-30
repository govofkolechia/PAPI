use super::{ResourceManager, ResourceSnapshot};
use std::{
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
    thread::{self, JoinHandle},
    time::Duration,
};

/// Events produced by the resource-monitoring thread.
#[derive(Debug, Clone, PartialEq)]
pub enum ResourceMonitorEvent {
    Snapshot(ResourceSnapshot),
    Error(String),
}

/// Runs RAM/CPU sampling and connectivity checks away from the interactive thread.
///
/// The monitor owns its ResourceManager. It never accesses PapiCore or the
/// Assistant runtime, so a slow connectivity probe cannot lock or delay chat.
pub struct ResourceMonitor {
    stop_tx: SyncSender<()>,
    event_rx: Receiver<ResourceMonitorEvent>,
    thread: Option<JoinHandle<()>>,
}

impl ResourceMonitor {
    /// Start monitoring at the requested interval.
    ///
    /// An initial RAM/CPU sample is published immediately; connectivity is
    /// checked on subsequent intervals. A zero interval is rejected.
    pub fn start(
        min_available_ram_bytes: u64,
        interval: Duration,
    ) -> Result<Self, String> {
        if interval.is_zero() {
            return Err("Resource monitor interval must be greater than zero.".into());
        }

        let (stop_tx, stop_rx) = mpsc::sync_channel::<()>(1);
        let (event_tx, event_rx) = mpsc::sync_channel::<ResourceMonitorEvent>(1);

        let thread = thread::Builder::new()
            .name("papi-resource-monitor".into())
            .spawn(move || {
                let mut manager = ResourceManager::new();
                manager.set_ram_reserve(min_available_ram_bytes);

                // Publish an initial RAM/CPU snapshot immediately. Internet
                // remains false until the first background connectivity probe.
                let initial = match manager.sample() {
                    Ok(snapshot) => ResourceMonitorEvent::Snapshot(snapshot),
                    Err(error) => ResourceMonitorEvent::Error(error),
                };
                if event_tx.send(initial).is_err() {
                    return;
                }

                loop {
                    match stop_rx.recv_timeout(interval) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }

                    manager.refresh_network_status();
                    let event = match manager.sample() {
                        Ok(snapshot) => ResourceMonitorEvent::Snapshot(snapshot),
                        Err(error) => ResourceMonitorEvent::Error(error),
                    };

                    // Keep monitoring even if the consumer is temporarily
                    // busy; never build an unbounded backlog of stale snapshots.
                    match event_tx.try_send(event) {
                        Ok(()) | Err(TrySendError::Full(_)) => {}
                        Err(TrySendError::Disconnected(_)) => break,
                    }
                }
            })
            .map_err(|error| format!("Could not start resource monitor: {error}"))?;

        Ok(Self {
            stop_tx,
            event_rx,
            thread: Some(thread),
        })
    }

    /// Receive the newest available event without blocking.
    pub fn try_recv(&self) -> Result<ResourceMonitorEvent, mpsc::TryRecvError> {
        self.event_rx.try_recv()
    }

    /// Stop the monitoring thread and wait for it to exit.
    pub fn shutdown(mut self) -> Result<(), String> {
        self.stop_and_join()
    }

    fn stop_and_join(&mut self) -> Result<(), String> {
        let _ = self.stop_tx.try_send(());
        if let Some(thread) = self.thread.take() {
            thread
                .join()
                .map_err(|_| "Resource monitor thread panicked.".to_string())?;
        }
        Ok(())
    }
}

impl Drop for ResourceMonitor {
    fn drop(&mut self) {
        let _ = self.stop_and_join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_monitor_interval() {
        let result = ResourceMonitor::start(4 * 1024 * 1024 * 1024, Duration::ZERO);
        assert!(result.is_err());
    }

    #[test]
    fn starts_and_stops_without_waiting_for_first_sample() {
        let monitor = ResourceMonitor::start(
            4 * 1024 * 1024 * 1024,
            Duration::from_secs(60),
        )
        .unwrap();

        monitor.shutdown().unwrap();
    }
}
