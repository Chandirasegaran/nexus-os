//! A picture that stands still, for the tests of everything around the screen.
//! It is sent once and then nothing is.

use bytes::Bytes;
use ironrdp_server::{
    BitmapUpdate, DesktopSize, DisplayContext, DisplayUpdate, KeyboardEvent, MouseEvent,
    PixelFormat, RdpServerDisplay, RdpServerDisplayUpdates, RdpServerInputHandler, ServerResult,
};
use std::num::{NonZeroU16, NonZeroUsize};

pub const SIZE: DesktopSize = DesktopSize {
    width: 1024,
    height: 768,
};

/// Eight upright bars, blue, green, red and so on, as BGRA.
fn bars() -> Option<BitmapUpdate> {
    let (width, height) = (usize::from(SIZE.width), usize::from(SIZE.height));
    let line: Vec<u8> = (0..width)
        .flat_map(|x| {
            let n = (x * 8 / width) as u8 + 1;
            let part = |bit: u8| if n & bit != 0 { 230 } else { 20 };
            [part(1), part(2), part(4), 255]
        })
        .collect();
    Some(BitmapUpdate {
        x: 0,
        y: 0,
        width: NonZeroU16::new(SIZE.width)?,
        height: NonZeroU16::new(SIZE.height)?,
        format: PixelFormat::BgrA32,
        stride: NonZeroUsize::new(width * 4)?,
        data: Bytes::from(line.repeat(height)),
    })
}

pub struct Still;

struct Updates(Option<BitmapUpdate>);

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        match self.0.take() {
            Some(bitmap) => Ok(Some(DisplayUpdate::Bitmap(bitmap))),
            None => std::future::pending().await,
        }
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Still {
    async fn size(&mut self) -> DesktopSize {
        SIZE
    }
    async fn updates(
        &mut self,
        _: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Updates(bars())))
    }
}

/// Keys and the pointer have nowhere to go yet.
pub struct Nowhere;

impl RdpServerInputHandler for Nowhere {
    fn keyboard(&mut self, _: KeyboardEvent) {}
    fn mouse(&mut self, _: MouseEvent) {}
}
