#![allow(clippy::unwrap_used)]

use crate::commands::{HostReply, HostRequest};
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
        let mut saved = Ok(None);
        let prepared =
            if request.generation == self.generation && self.check_view_request(&request).is_ok() {
                saved = self.decode_file_restore(&request.command).transpose();
                match &saved {
                    Ok(saved) => self
                        .plan_media_reads(&request, saved.as_ref().map(|saved| &saved.state))
                        .and_then(|plan| {
                            if plan.is_empty() {
                                Ok(Default::default())
                            } else {
                                Err("This owner fixture must supply inline prepared sources".into())
                            }
                        }),
                    Err(cause) => Err(cause.clone()),
                }
            } else {
                Ok(Default::default())
            };
        self.execute_prepared(request, prepared, saved.ok().flatten())
    }
}
