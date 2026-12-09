#![allow(clippy::unwrap_used)]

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
