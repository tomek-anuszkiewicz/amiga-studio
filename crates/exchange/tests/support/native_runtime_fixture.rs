//! Native fixtures that construct startup values and hold runtime mailboxes.

#[cfg(feature = "native-test-observation")]
use super::HostInputSender;
#[cfg(test)]
use super::MachineOwner;
use super::Startup;

impl Startup {
    #[cfg(test)]
    pub(crate) fn from_owner(owner: MachineOwner) -> Self {
        Self {
            prepared: Some(Box::new(owner)),
            ..Default::default()
        }
    }

    #[cfg(feature = "native-test-observation")]
    pub fn with_native_fixture(mut self, fixture: crate::test_support::NativeFixture) -> Self {
        self.native_fixture = Some(fixture);
        self
    }
}

#[cfg(feature = "native-test-observation")]
impl HostInputSender {
    /// Runs a native test action while the real input mailbox is held.
    pub fn with_input_queue_held(&self, action: impl FnOnce()) -> bool {
        let Ok(_mailboxes) = self.shared.mailboxes.try_lock() else {
            return false;
        };
        action();
        true
    }
}
