#![allow(clippy::unwrap_used)]

use crate::host_commands::{HostReply, HostRequest};
use crate::test_support::binary_fixture::LoadBinaryFixture;
use config::{A500Config, VideoStandard};
use debugger::DebuggerSession;

pub fn session(standard: VideoStandard) -> Box<DebuggerSession> {
    let mut session = Box::new(DebuggerSession::from_config(A500Config::standard_1mb(
        standard,
    )));
    session.load_binary(0x1000, &[0x60, 0xfe], true).unwrap();

    session
}

impl super::MachineOwner {
    pub fn execute(&mut self, request: HostRequest) -> HostReply {
        let mut errors = Vec::new();
        let prepared =
            if request.generation == self.generation && self.check_view_request(&request).is_ok() {
                self.plan_adf_reads(&request.command)
                    .and_then(|reads| reads.read_on_host(&mut errors))
            } else {
                Ok(Default::default())
            };
        let mut reply = self.execute_prepared(request, prepared);
        crate::host::host_media::append_preparation_failures(&mut reply, errors);
        reply
    }
}
