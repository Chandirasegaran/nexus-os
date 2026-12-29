//! What IronRDP asks of a desktop: its picture, and somewhere for keys, the
//! pointer and the wheel. It asks only once somebody has signed in.

use std::{
    num::{NonZeroU16, NonZeroUsize},
    sync::{Arc, Mutex, PoisonError},
};

use ironrdp_pdu::input::fast_path::SynchronizeFlags;
use ironrdp_server::{
    BitmapUpdate, DesktopSize, DisplayContext, DisplayUpdate, KeyboardEvent, MouseButton,
    MouseEvent, PixelFormat, RGBAPointer, RdpServerDisplay, RdpServerDisplayUpdates,
    RdpServerInputHandler, ServerResult,
};
use nexus_ipc::remote::Act;
use tokio::sync::{mpsc, watch};

use crate::{
    keys,
    link::{Acts, Picture, Viewer},
};

/// Who is connected, as the window manager is to show it.
pub type Peer = Arc<Mutex<String>>;

pub struct Screen {
    pub size: watch::Receiver<(u16, u16)>,
    pub viewer: Viewer,
    pub acts: Acts,
    pub peer: Peer,
}

#[async_trait::async_trait]
impl RdpServerDisplay for Screen {
    async fn size(&mut self) -> DesktopSize {
        let (width, height) = *self.size.borrow();
        DesktopSize { width, height }
    }

    async fn updates(
        &mut self,
        context: DisplayContext,
    ) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        let (send, receive) = mpsc::unbounded_channel();
        *self.viewer.lock().unwrap_or_else(PoisonError::into_inner) = Some(send);
        // Signed in: the window manager sends the whole picture from here on.
        let from = self.peer.lock().unwrap_or_else(PoisonError::into_inner).clone();
        // Without a pointer cache the shape would be dropped on the way, and
        // they would see no pointer at all.
        let pointer = match context.pointer_cache_size {
            0 => 0,
            _ => context.max_pointer_size.into(),
        };
        self.acts.send(Act::Connected { from, pointer });
        Ok(Box::new(Updates {
            receive,
            acts: self.acts.clone(),
            started: pointer != 0,
        }))
    }

    async fn offers_display_control(&mut self) -> bool {
        // The picture is the screen as it is; the other side scales it.
        false
    }
}

struct Updates {
    receive: mpsc::UnboundedReceiver<Picture>,
    acts: Acts,
    started: bool,
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        // The pointer is in the picture: theirs would be a second one.
        if !std::mem::replace(&mut self.started, true) {
            return Ok(Some(DisplayUpdate::HidePointer));
        }
        loop {
            // Receiving is safe to give up halfway, as the server asks.
            let Some(picture) = self.receive.recv().await else {
                return std::future::pending().await;
            };
            match picture {
                // Asked for the next: what came before is on its way.
                Picture::End => self.acts.send(Act::Seen),
                Picture::PointerHidden => return Ok(Some(DisplayUpdate::HidePointer)),
                Picture::Pointer {
                    width,
                    height,
                    hot_x,
                    hot_y,
                    mut rgba,
                } => {
                    wire_pointer(&mut rgba, usize::from(width) * 4);
                    return Ok(Some(DisplayUpdate::RGBAPointer(RGBAPointer {
                        cache_index: 0,
                        width,
                        height,
                        hot_x,
                        hot_y,
                        data: rgba,
                    })));
                }
                Picture::Resize(width, height) => {
                    return Ok(Some(DisplayUpdate::Resize(DesktopSize { width, height })));
                }
                Picture::Tile { x, y, w, h, rgba } => {
                    let (Some(width), Some(height), Some(stride)) = (
                        NonZeroU16::new(w),
                        NonZeroU16::new(h),
                        NonZeroUsize::new(usize::from(w) * 4),
                    ) else {
                        continue;
                    };
                    return Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
                        x,
                        y,
                        width,
                        height,
                        format: PixelFormat::RgbA32,
                        data: rgba.into(),
                        stride,
                    })));
                }
            }
        }
    }
}

/// A pointer shape as RDP carries it: rows from the bottom up, BGRA, colour not
/// multiplied by the alpha.
fn wire_pointer(rgba: &mut [u8], stride: usize) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        let alpha = u16::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for colour in &mut pixel[..3] {
                *colour = ((u16::from(*colour) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let rows = rgba.len() / stride;
    for row in 0..rows / 2 {
        let (upper, lower) = rgba.split_at_mut((rows - 1 - row) * stride);
        upper[row * stride..(row + 1) * stride].swap_with_slice(&mut lower[..stride]);
    }
}

pub struct Input(pub Acts);

impl RdpServerInputHandler for Input {
    fn keyboard(&mut self, event: KeyboardEvent) {
        let act = match event {
            KeyboardEvent::Pressed {
                code,
                extended,
                extended1: false,
            } => keys::code(code, extended).map(|code| Act::Key { code, down: true }),
            KeyboardEvent::Released {
                code,
                extended,
                extended1: false,
            } => keys::code(code, extended).map(|code| Act::Key { code, down: false }),
            // Pause, which nothing here needs.
            KeyboardEvent::Pressed { .. } | KeyboardEvent::Released { .. } => None,
            KeyboardEvent::UnicodePressed(unit) => {
                char::from_u32(unit.into()).map(|ch| Act::Char { ch, down: true })
            }
            KeyboardEvent::UnicodeReleased(_) => None,
            KeyboardEvent::Synchronize(flags) => Some(Act::Locks {
                caps: flags.contains(SynchronizeFlags::CAPS_LOCK),
                num: flags.contains(SynchronizeFlags::NUM_LOCK),
            }),
        };
        if let Some(act) = act {
            self.0.send(act);
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        let at = |x: u16, y: u16| Act::Move {
            x: x.into(),
            y: y.into(),
        };
        match event {
            MouseEvent::Move { x, y } => self.0.send(at(x, y)),
            MouseEvent::Button {
                x,
                y,
                button,
                pressed,
            } => {
                self.0.send(at(x, y));
                // The kernel's BTN_LEFT and its neighbours.
                let button = match button {
                    MouseButton::Left => 0x110,
                    MouseButton::Right => 0x111,
                    MouseButton::Middle => 0x112,
                    MouseButton::X1 => 0x113,
                    MouseButton::X2 => 0x114,
                    _ => return,
                };
                self.0.send(Act::Button {
                    button,
                    down: pressed,
                });
            }
            // RDP counts up and away as positive; here down is.
            MouseEvent::VerticalScroll { value } => self.0.send(Act::Wheel {
                x: 0,
                y: -i32::from(value),
            }),
            MouseEvent::HorizontalScroll { value } => self.0.send(Act::Wheel {
                x: value.into(),
                y: 0,
            }),
            MouseEvent::Scroll { x, y } => self.0.send(Act::Wheel { x, y: -y }),
            // Relative movement is for games, which are not shared this way.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_goes_bottom_up_in_bgra_and_unmultiplied() {
        // Two rows of one pixel: opaque red above, half clear white below.
        let mut shape = vec![255, 0, 0, 255, 128, 128, 128, 128];
        wire_pointer(&mut shape, 4);
        assert_eq!(shape, [255, 255, 255, 128, 0, 0, 255, 255]);
        // Three rows: the middle one stays where it is.
        let mut shape = vec![1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255];
        wire_pointer(&mut shape, 4);
        assert_eq!([shape[2], shape[6], shape[10]], [3, 2, 1]);
    }
}
