//! VPN Guard (`C2`): interface watcher, automatic pause/resume, and opt-in IP leak check.

use std::time::{Duration, Instant};

use crate::planner::{VpnAction, VpnState, vpn_action};
use crate::vpn::{IpCheckStatus, VpnInterface};

use super::{CatalogReply, Controller};

/// How often the active VPN interface is polled.
const VPN_POLL_INTERVAL: Duration = Duration::from_secs(3);

impl Controller {
    /// Polls the configured VPN interface if due.
    pub(super) fn maybe_poll_vpn(&mut self) {
        let iface = self
            .library
            .settings
            .vpn_interface
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        if iface.is_none() && self.vpn_state == VpnState::Running {
            return;
        }
        if self.last_vpn_poll.elapsed() < VPN_POLL_INTERVAL {
            return;
        }
        self.last_vpn_poll = Instant::now();
        self.poll_vpn_now(iface);
    }

    /// Triggers an immediate VPN interface status check.
    pub(super) fn poll_vpn_now(&self, iface: Option<String>) {
        let tx = self.catalog_tx.clone();
        tokio::task::spawn_blocking(move || {
            let up = iface.is_none_or(|name| crate::vpn::is_interface_up(&name));
            let _ = tx.try_send(CatalogReply::VpnStatus(up));
        });
    }

    /// Refreshes the list of local network interfaces for Settings.
    pub(super) fn refresh_network_interfaces(&self) {
        let tx = self.catalog_tx.clone();
        tokio::task::spawn_blocking(move || {
            let list: Vec<VpnInterface> = crate::vpn::list_interfaces();
            let _ = tx.try_send(CatalogReply::VpnInterfaces(list));
        });
    }

    /// Runs the opt-in IP leak check against `api.ipify.org`.
    pub(super) fn start_ip_leak_check(&mut self) {
        self.ip_check = IpCheckStatus::Checking;
        self.publish();
        let proxy = {
            let trimmed = self.library.settings.socks5_proxy.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let tx = self.catalog_tx.clone();
        tokio::spawn(async move {
            let result = crate::vpn::check_ip_leak(proxy.as_deref()).await;
            let _ = tx.send(CatalogReply::IpCheck(result)).await;
        });
    }

    /// Applies a polled interface status through the pure [`vpn_action`] state machine.
    pub(super) async fn on_vpn_status(&mut self, iface_up: bool) {
        let guard_enabled = self
            .library
            .settings
            .vpn_interface
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());

        match vpn_action(self.vpn_state, guard_enabled, iface_up) {
            VpnAction::Pause => {
                let paused = self.engine.pause_all().await;
                self.vpn_paused_ids.extend(paused);
                self.vpn_state = VpnState::PausedByVpn;
                tracing::warn!(
                    interface = ?self.library.settings.vpn_interface,
                    "VPN interface is down; paused torrent downloads"
                );
                self.publish();
            }
            VpnAction::Resume => {
                let ids = std::mem::take(&mut self.vpn_paused_ids);
                self.vpn_state = VpnState::Running;
                self.engine.resume_ids(&ids).await;
                tracing::info!("VPN interface is back; resumed torrent downloads");
                self.publish();
            }
            VpnAction::None => {}
        }
    }
}
