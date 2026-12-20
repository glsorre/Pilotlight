//! The mesh network that connects the Mac, the hosts and the relay. The rest of the Mac app uses only
//! this interface. To add a network, write a plugin and add it to `MESHES`.

pub(crate) mod tailscale;

use std::net::IpAddr;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Via {
    /// The address outside the mesh network at which the device answers.
    Direct(IpAddr),
    Relayed,
}

/// How the mesh network reaches a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reached {
    pub via: Via,
    /// The evidence, for the user.
    pub detail: String,
}

/// One mesh network. It only observes: it never changes the network. `device` is a name or an
/// address in it. It becomes an argument of a command, so check it with `is_argument` first: saved
/// settings already are.
pub(crate) trait Mesh: Send + Sync {
    /// For the user.
    fn name(&self) -> &'static str;

    /// Takes its time to find a direct path. "Relayed" goes to `on_progress` at once if it may still
    /// change. Err = not reached, with the reason.
    fn probe(&self, device: &str, on_progress: &dyn Fn(Reached)) -> Result<Reached, String>;

    /// A short look, for a decision that can wait a few seconds. None = not reached.
    fn quick_look(&self, device: &str) -> Option<Reached>;

    /// Whether the device answers right now, over any path. Ok(Err) = no answer, with the network's
    /// message. Err = it cannot be asked at all.
    fn answers(&self, device: &str) -> Result<Result<(), String>, String>;

    /// Whether the address belongs to the network.
    fn owns(&self, ip: IpAddr) -> bool;

    /// The Mac's interface into the network. None = not connected, or not known.
    fn interface(&self) -> Option<String>;
}

/// Takes the configured path of the network's program. None = look in the usual places.
type Start = fn(Option<&str>) -> Arc<dyn Mesh>;

const MESHES: &[Start] = &[tailscale::start];

/// The one mesh network of the whole setup. There is nothing to choose yet.
pub(crate) fn mesh(program: Option<&str>) -> Arc<dyn Mesh> {
    MESHES[0](program)
}
