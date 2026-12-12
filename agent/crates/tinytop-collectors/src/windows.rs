use tinytop_types::{RuntimeKind, SystemSnapshot};

use crate::{Collector, CollectorConfig, CollectorResult, common::SysinfoCollector};

#[derive(Default)]
pub struct WindowsCollector {
    inner: SysinfoCollector,
    configure_calls: u64,
}

impl WindowsCollector {
    /// Number of times `configure` has run; lets the daemon's tests prove the
    /// collector is reconfigured exactly when settings change.
    pub fn configure_calls(&self) -> u64 {
        self.configure_calls
    }

    pub fn collect(&mut self) -> CollectorResult<SystemSnapshot> {
        self.inner.collect(
            RuntimeKind::Windows,
            "windows",
            "Windows",
            "native Windows collector using sysinfo",
        )
    }
}

impl Collector for WindowsCollector {
    fn configure(&mut self, config: CollectorConfig) {
        self.configure_calls = self.configure_calls.saturating_add(1);
        self.inner.configure(config);
    }

    fn collect(&mut self) -> CollectorResult<SystemSnapshot> {
        Self::collect(self)
    }
}
