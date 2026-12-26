//! The infrared lamp of a camera. Many laptops leave it off until a program asks
//! for it, through the control Microsoft defined for Windows Hello ("Microsoft
//! extensions to USB Video Class 1.5", 2.2.2.6, Face Authentication). Asked for
//! "alternating frame illumination", the lamp is on in every other picture.
//!
//! Only this published control is ever written, only on the unit that carries
//! Microsoft's own number, and what was set before is put back.

use std::{
    ffi::{c_ulong, c_void},
    fs::File,
    io,
    os::fd::AsRawFd,
    path::Path,
};

/// {0F3F95DC-2632-4C4E-92C9-A04782F43BC8}, as it lies in the descriptor.
const MICROSOFT: [u8; 16] = [
    0xdc, 0x95, 0x3f, 0x0f, 0x32, 0x26, 0x4e, 0x4c, 0x92, 0xc9, 0xa0, 0x47, 0x82, 0xf4, 0x3b, 0xc8,
];
const FACE: u8 = 6;
/// The lamp is on in every other picture.
const ALTERNATE: u8 = 1 << 1;

const SET_CUR: u8 = 0x01;
const GET_CUR: u8 = 0x81;
const GET_MAX: u8 = 0x83;
const GET_LEN: u8 = 0x85;

/// `struct uvc_xu_control_query`.
#[repr(C)]
struct Query {
    unit: u8,
    selector: u8,
    query: u8,
    size: u16,
    data: *mut u8,
}

const CTRL_QUERY: c_ulong =
    ((3 << 30) | ((size_of::<Query>() as u32) << 16) | ((b'u' as u32) << 8) | 0x21) as c_ulong;

fn query(file: &File, unit: u8, query: u8, data: &mut [u8]) -> io::Result<()> {
    let size = u16::try_from(data.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut q = Query { unit, selector: FACE, query, size, data: data.as_mut_ptr() };
    // SAFETY: the request's size is that of `Query`, whose data and size are
    // those of `data`, which outlives the call.
    let r = unsafe {
        libc::ioctl(file.as_raw_fd(), CTRL_QUERY, std::ptr::from_mut(&mut q).cast::<c_void>())
    };
    if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The unit of video interface `interface` that has the control, in the raw
/// descriptors of the USB device.
fn unit(descriptors: &[u8], interface: u8) -> Option<u8> {
    let mut rest = descriptors;
    let mut here = None;
    while let [length, kind, ..] = *rest {
        let one = rest.get(..usize::from(length)).filter(|o| o.len() >= 2)?;
        rest = &rest[one.len()..];
        match kind {
            4 => here = one.get(2).copied(),
            // An extension unit: number, name, controls, sources, controls' bits.
            0x24 if here == Some(interface) && one.get(2) == Some(&6) => {
                let bits = one.get(21).and_then(|pins| one.get(23 + usize::from(*pins)));
                if one.get(4..20) == Some(&MICROSOFT[..])
                    && bits.is_some_and(|b| b & (1 << (FACE - 1)) != 0)
                {
                    return one.get(3).copied();
                }
            }
            _ => {}
        }
    }
    None
}

/// What to set so that every stream that can light alternately does. The form
/// is a count, then for each stream its interface and seven bytes of flags;
/// `most` says what each stream can do. `None`: none can.
fn alternate(most: &[u8]) -> Option<Vec<u8>> {
    let count = usize::from(*most.first()?);
    let mut want = vec![0; most.len()];
    for entry in most[1..].as_chunks::<8>().0.iter().take(count) {
        if entry[1] & ALTERNATE != 0 {
            let at = 1 + 8 * usize::from(want[0]);
            (want[at], want[at + 1]) = (entry[0], ALTERNATE);
            want[0] += 1;
        }
    }
    (want[0] > 0).then_some(want)
}

/// The lamp switched on by us. It is put back as it was by [`Lamp::restore`].
pub struct Lamp {
    unit: u8,
    before: Vec<u8>,
}

impl Lamp {
    /// Ask the camera `file` for a lamp that goes on and off; `device` is its
    /// interface in `/sys`. `None`: it has no such control, or needs no asking.
    pub fn ask(file: &File, device: &Path) -> Option<Self> {
        let interface = std::fs::read_to_string(device.join("bInterfaceNumber")).ok()?;
        let interface = u8::from_str_radix(interface.trim(), 16).ok()?;
        let descriptors = std::fs::read(device.parent()?.join("descriptors")).ok()?;
        let unit = unit(&descriptors, interface)?;
        let mut length = [0; 2];
        query(file, unit, GET_LEN, &mut length).ok()?;
        let length = usize::from(u16::from_le_bytes(length));
        if !(9..=257).contains(&length) {
            return None;
        }
        let (mut most, mut before) = (vec![0; length], vec![0; length]);
        query(file, unit, GET_MAX, &mut most).ok()?;
        query(file, unit, GET_CUR, &mut before).ok()?;
        let mut want = alternate(&most)?;
        if want == before {
            return None;
        }
        match query(file, unit, SET_CUR, &mut want) {
            Ok(()) => Some(Self { unit, before }),
            Err(e) => {
                eprintln!("nexus-faced: the camera refused to switch its lamp: {e}");
                None
            }
        }
    }

    pub fn restore(&mut self, file: &File) {
        let _ = query(file, self.unit, SET_CUR, &mut self.before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From a Lenovo Yoga Slim 7: the colour camera is interface 0, the
    /// infrared one interface 2.
    fn yoga() -> Vec<u8> {
        let interface = |n: u8| vec![9, 4, n, 0, 1, 14, 1, 0, 0];
        let microsoft = |unit: u8, controls: u8, bits: [u8; 3]| {
            let mut d = vec![27, 0x24, 6, unit];
            d.extend(MICROSOFT);
            d.extend([controls, 1, 4, 3]);
            d.extend(bits);
            d[0] = d.len() as u8;
            d
        };
        [
            vec![18, 1, 0, 2, 0xef, 2, 1, 64, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            interface(0),
            microsoft(8, 1, [0, 1, 0]),
            interface(2),
            vec![9, 0x24, 3, 12, 1, 1, 0, 14, 0],
            microsoft(14, 4, [0x26, 1, 0]),
        ]
        .concat()
    }

    #[test]
    fn only_the_published_control_of_that_camera_is_found() {
        let d = yoga();
        assert_eq!(unit(&d, 2), Some(14));
        // The colour camera has the unit without this control.
        assert_eq!(unit(&d, 0), None);
        assert_eq!(unit(&d, 5), None);
        // Another maker's unit.
        let at = d.windows(16).rposition(|w| w == MICROSOFT).unwrap();
        let mut other = d.clone();
        other[at] ^= 1;
        assert_eq!(unit(&other, 2), None);
        // Cut off or with a length of nothing: no fault and no guess.
        for n in 0..d.len() {
            let _ = unit(&d[..n], 2);
        }
        assert_eq!(unit(&[0, 0, 0], 0), None);
    }

    #[test]
    fn every_stream_that_can_is_asked_and_no_other() {
        // The Yoga: one stream, interface 3, "off" or "alternate".
        assert_eq!(alternate(&[1, 3, 3, 0, 0, 0, 0, 0, 0]), Some(vec![1, 3, 2, 0, 0, 0, 0, 0, 0]));
        let mut two = vec![2, 3, 4, 0, 0, 0, 0, 0, 0];
        // The first can only take away the background.
        two.extend([11, 2, 0, 0, 0, 0, 0, 0]);
        let want = alternate(&two).unwrap();
        assert_eq!(want[..3], [1, 11, 2]);
        assert_eq!(want.len(), two.len());
        for none in [&[][..], &[0; 9], &[1, 3, 1, 0, 0, 0, 0, 0, 0], &[9, 3]] {
            assert_eq!(alternate(none), None, "{none:?}");
        }
    }

    #[test]
    fn the_number_is_the_kernels() {
        assert_eq!(CTRL_QUERY, 0xc010_7521);
    }
}
