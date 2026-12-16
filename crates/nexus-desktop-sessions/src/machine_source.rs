//! An explicit machine registry keeps fixtures separate from live app connections.
use crate::machines::Machines;
use std::sync::Arc;

pub struct MachineSource {
    pub machines: Arc<Machines>,
    pub restore_sign_in: bool,
}
impl MachineSource {
    pub fn configured() -> Self {
        Self {
            machines: crate::machines::get(),
            restore_sign_in: true,
        }
    }
    /// For the app's tests: a registry that panics on any remote connect, and no saved sign-in.
    #[cfg(any(test, feature = "test-support"))]
    pub fn isolated() -> Self {
        Self {
            machines: Machines::new(
                Arc::new(|_| panic!("isolated workspace fixtures must not connect to remote machines")),
                nexus_remote::machine::Backoff::default(),
                crate::code_run::runtime(),
            ),
            restore_sign_in: false,
        }
    }
}
