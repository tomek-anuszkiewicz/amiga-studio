use crate::host_video::{FrameInfo, PictureChoice, VideoExchange, VideoExchangeError};
#[derive(Debug, PartialEq, Eq)]
pub enum VideoRead<T> {
    Pending,
    Discarded,
    Frame(T),
}

pub trait InspectPicture {
    fn try_consume<T>(
        &self,
        generation: u64,
        read: impl FnOnce(FrameInfo, &[u32]) -> T,
    ) -> Result<VideoRead<T>, VideoExchangeError>;
}
impl InspectPicture for VideoExchange {
    fn try_consume<T>(
        &self,
        generation: u64,
        read: impl FnOnce(FrameInfo, &[u32]) -> T,
    ) -> Result<VideoRead<T>, VideoExchangeError> {
        let (frame, discarded) = self.take(
            |info| {
                if info.generation == generation {
                    PictureChoice::Accept
                } else {
                    PictureChoice::Discard
                }
            },
            false,
            || {},
        )?;
        Ok(match frame {
            Some(frame) => VideoRead::Frame(read(frame.info, frame.pixels())),
            None if discarded => VideoRead::Discarded,
            None => VideoRead::Pending,
        })
    }
}
