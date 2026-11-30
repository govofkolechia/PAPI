use std::time::Duration;

/// Checks whether the public internet is reachable.
///
/// A successful response must be HTTP 204. Captive portals and ordinary
/// web pages are not treated as proof of internet connectivity.
#[derive(Debug, Clone)]
pub struct NetworkMonitor {
    client: reqwest::blocking::Client,
}

impl Default for NetworkMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkMonitor {
    pub fn new() -> Self {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());

        Self { client }
    }

    /// Return true when at least one connectivity-check endpoint responds.
    pub fn is_internet_available(&self) -> bool {
        const ENDPOINTS: [&str; 2] = [
            "https://connectivitycheck.gstatic.com/generate_204",
            "https://www.google.com/generate_204",
        ];

        ENDPOINTS.iter().any(|endpoint| {
            self.client
                .get(*endpoint)
                .send()
                .is_ok_and(|response| response.status() == reqwest::StatusCode::NO_CONTENT)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_network_monitor() {
        let _monitor = NetworkMonitor::new();
    }
}
