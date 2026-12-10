//! Battery offset persisted independently of the machine's save files.

use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RtcBattery {
    pub offset_seconds: i64,
}

impl RtcBattery {
    pub(crate) fn from_core(battery: rtc::RtcBattery) -> Self {
        Self {
            offset_seconds: battery.offset_seconds,
        }
    }

    pub(crate) fn into_core(self) -> rtc::RtcBattery {
        rtc::RtcBattery {
            offset_seconds: self.offset_seconds,
        }
    }
}
