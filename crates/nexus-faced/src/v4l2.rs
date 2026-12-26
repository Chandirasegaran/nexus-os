//! Finding the infrared camera and taking its pictures, through Linux's video
//! interface. Infrared here means: a camera that is a piece of hardware and
//! offers grey pictures and nothing else. An ordinary camera offers colour, and
//! a made-up camera of the software kind is no piece of hardware.

use crate::{Cameras, Frame, Lens, Stream, lamp::Lamp};
use std::{
    ffi::{c_int, c_ulong, c_void},
    fs::{self, File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

const CAPTURE: u32 = 1; // V4L2_CAP_VIDEO_CAPTURE, also the buffer type
const STREAMING: u32 = 0x0400_0000;
const MMAP: u32 = 1;
const GREY: u32 = u32::from_le_bytes(*b"GREY");
/// Grey in other depths: still an infrared camera, though not one we read yet.
const DEEP_GREY: [u32; 4] = [
    u32::from_le_bytes(*b"Y10 "),
    u32::from_le_bytes(*b"Y12 "),
    u32::from_le_bytes(*b"Y16 "),
    u32::from_le_bytes(*b"Y8I "),
];

#[repr(C)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct FmtDesc {
    index: u32,
    kind: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

/// `struct v4l2_format`: a type and a union of 200 bytes, aligned to 8.
#[repr(C)]
struct Format {
    kind: u32,
    pad: u32,
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    rest: [u32; 44],
}

#[repr(C)]
struct RequestBuffers {
    count: u32,
    kind: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
struct Buffer {
    index: u32,
    kind: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    timestamp: [u64; 2],
    timecode: [u32; 4],
    sequence: u32,
    memory: u32,
    offset: u64,
    length: u32,
    reserved2: u32,
    request_fd: u32,
}

const READ: u32 = 2;
const WRITE: u32 = 1;

/// `_IOC` of the kernel, for the `V` family.
const fn code<T>(direction: u32, number: u32) -> c_ulong {
    ((direction << 30) | ((size_of::<T>() as u32) << 16) | ((b'V' as u32) << 8) | number) as c_ulong
}

const QUERYCAP: c_ulong = code::<Capability>(READ, 0);
const ENUM_FMT: c_ulong = code::<FmtDesc>(READ | WRITE, 2);
const S_FMT: c_ulong = code::<Format>(READ | WRITE, 5);
const REQBUFS: c_ulong = code::<RequestBuffers>(READ | WRITE, 8);
const QUERYBUF: c_ulong = code::<Buffer>(READ | WRITE, 9);
const QBUF: c_ulong = code::<Buffer>(READ | WRITE, 15);
const DQBUF: c_ulong = code::<Buffer>(READ | WRITE, 17);
const STREAMON: c_ulong = code::<c_int>(WRITE, 18);

fn zeroed<T>() -> T {
    // SAFETY: used only for the plain number structures above.
    unsafe { std::mem::zeroed() }
}

fn ioctl<T>(file: &File, request: c_ulong, value: &mut T) -> io::Result<()> {
    loop {
        // SAFETY: the request's size is that of `T`, which `value` points to.
        let r = unsafe {
            libc::ioctl(file.as_raw_fd(), request, std::ptr::from_mut(value).cast::<c_void>())
        };
        if r == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
}

/// What the formats of a camera say about it.
#[derive(Debug, PartialEq, Eq)]
enum Sees {
    /// Grey only; true when in the form we read.
    Infrared(bool),
    Colour,
    Nothing,
}

fn judge(formats: &[u32]) -> Sees {
    let grey = |f: &u32| *f == GREY || DEEP_GREY.contains(f);
    if formats.is_empty() {
        Sees::Nothing
    } else if formats.iter().all(grey) {
        Sees::Infrared(formats.contains(&GREY))
    } else {
        Sees::Colour
    }
}

fn look_at(path: &Path) -> io::Result<Sees> {
    let file = open(path)?;
    let mut cap: Capability = zeroed();
    ioctl(&file, QUERYCAP, &mut cap)?;
    if cap.device_caps & CAPTURE == 0 || cap.device_caps & STREAMING == 0 {
        return Ok(Sees::Nothing);
    }
    let mut formats = Vec::new();
    for index in 0..32 {
        let mut desc: FmtDesc = zeroed();
        desc.index = index;
        desc.kind = CAPTURE;
        if ioctl(&file, ENUM_FMT, &mut desc).is_err() {
            break;
        }
        formats.push(desc.pixelformat);
    }
    Ok(judge(&formats))
}

/// Which piece of hardware a camera is: the USB vendor, product and serial
/// number, or for another bus its name and place. `None` for a camera made up
/// by software, which hangs on no bus.
fn identity(sys: &Path, node: &str) -> Option<String> {
    let device = fs::canonicalize(sys.join(node).join("device")).ok()?;
    let bus = fs::canonicalize(device.join("subsystem")).ok()?;
    let bus = bus.file_name()?.to_str()?;
    if device.components().any(|c| c.as_os_str() == "virtual") {
        return None;
    }
    let read = |p: PathBuf| fs::read_to_string(p).ok().map(|s| s.trim().to_owned());
    match bus {
        // The video part is one interface; the device is its parent.
        "usb" => {
            let part = |f: &str| read(device.parent()?.join(f));
            Some(format!(
                "usb {}:{} {}",
                part("idVendor")?,
                part("idProduct")?,
                part("serial").unwrap_or_default()
            ))
        }
        "pci" | "platform" | "i2c" => Some(format!(
            "{bus} {} {}",
            read(sys.join(node).join("name"))?,
            device.file_name()?.to_str()?
        )),
        _ => None,
    }
}

/// The cameras of this computer, looked at afresh at each question.
pub struct System {
    pub dev: PathBuf,
    pub sys: PathBuf,
}

impl Default for System {
    fn default() -> Self {
        Self {
            dev: "/dev".into(),
            sys: "/sys/class/video4linux".into(),
        }
    }
}

/// The name a person knows a camera by: the device's own where it has one, since
/// the kernel cuts its name short.
fn name(sys: &Path, node: &str) -> String {
    let read = |p: PathBuf| {
        let text: String = fs::read_to_string(p).ok()?.chars().filter(|c| !c.is_control()).collect();
        Some(text.trim().chars().take(60).collect::<String>()).filter(|t| !t.is_empty())
    };
    let device = fs::canonicalize(sys.join(node).join("device")).ok();
    device
        .and_then(|d| read(d.parent()?.join("product")))
        .or_else(|| read(sys.join(node).join("name")))
        .unwrap_or_else(|| "Camera".into())
}

impl System {
    /// Every camera that gives pictures, with its device file.
    fn find(&self) -> Vec<(PathBuf, Lens)> {
        let mut nodes: Vec<(u32, String)> = fs::read_dir(&self.dev)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                Some((name.strip_prefix("video")?.parse().ok()?, name))
            })
            .collect();
        nodes.sort();
        let mut all: Vec<(PathBuf, Lens)> = Vec::new();
        for (_, node) in nodes {
            let path = self.dev.join(&node);
            let (id, infrared) = match look_at(&path) {
                Ok(Sees::Infrared(true)) => match identity(&self.sys, &node) {
                    Some(id) => (id, true),
                    None => continue,
                },
                Ok(Sees::Colour) => (String::new(), false),
                _ => continue,
            };
            // Two that nothing tells apart: the first is the one meant.
            if infrared && all.iter().any(|(_, l)| l.id == id) {
                continue;
            }
            all.push((path, Lens { name: name(&self.sys, &node), id, infrared }));
        }
        all
    }
}

impl Cameras for System {
    fn list(&self) -> Vec<Lens> {
        self.find().into_iter().map(|f| f.1).collect()
    }

    fn open(&self, id: &str) -> io::Result<Box<dyn Stream>> {
        let mut all = self.find().into_iter();
        let (path, _) = all.find(|(_, l)| l.infrared && l.id == id).ok_or(io::ErrorKind::NotFound)?;
        let node = path.file_name().unwrap_or_default();
        let device = fs::canonicalize(self.sys.join(node).join("device"))?;
        Ok(Box::new(Capture::start(&path, &device)?))
    }
}

struct Mapped {
    at: *mut c_void,
    length: usize,
}

struct Capture {
    file: File,
    buffers: Vec<Mapped>,
    width: usize,
    height: usize,
    stride: usize,
    lamp: Option<Lamp>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        for b in &self.buffers {
            // SAFETY: mapped by us with this length; wiped, then let go.
            unsafe {
                std::ptr::write_bytes(b.at.cast::<u8>(), 0, b.length);
                libc::munmap(b.at, b.length);
            }
        }
        if let Some(lamp) = &mut self.lamp {
            lamp.restore(&self.file);
        }
        // Closing the file stops the stream and the camera's light.
    }
}

impl Capture {
    fn start(path: &Path, device: &Path) -> io::Result<Self> {
        let file = open(path)?;
        let mut format: Format = zeroed();
        format.kind = CAPTURE;
        (format.width, format.height, format.pixelformat) = (640, 360, GREY);
        ioctl(&file, S_FMT, &mut format)?;
        let (width, height) = (format.width as usize, format.height as usize);
        let stride = (format.bytesperline as usize).max(width);
        let bad = || io::Error::from(io::ErrorKind::InvalidData);
        if format.pixelformat != GREY || !(64..=4096).contains(&width) || !(64..=4096).contains(&height)
        {
            return Err(bad());
        }
        let mut request: RequestBuffers = zeroed();
        (request.count, request.kind, request.memory) = (4, CAPTURE, MMAP);
        ioctl(&file, REQBUFS, &mut request)?;
        let lamp = Lamp::ask(&file, device);
        let mut capture = Self { file, buffers: Vec::new(), width, height, stride, lamp };
        for index in 0..request.count.min(8) {
            let mut buffer = capture.buffer(index);
            ioctl(&capture.file, QUERYBUF, &mut buffer)?;
            let length = buffer.length as usize;
            // SAFETY: the driver gave this offset and length for this file.
            let at = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    length,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    capture.file.as_raw_fd(),
                    buffer.offset as libc::off_t,
                )
            };
            if at == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            capture.buffers.push(Mapped { at, length });
            ioctl(&capture.file, QBUF, &mut buffer)?;
        }
        let mut kind = CAPTURE as c_int;
        ioctl(&capture.file, STREAMON, &mut kind)?;
        Ok(capture)
    }

    fn buffer(&self, index: u32) -> Buffer {
        let mut b: Buffer = zeroed();
        (b.index, b.kind, b.memory) = (index, CAPTURE, MMAP);
        b
    }
}

impl Stream for Capture {
    fn next_frame(&mut self) -> io::Result<Frame> {
        let mut p = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one descriptor of ours, one second at most.
        if unsafe { libc::poll(&mut p, 1, 1000) } <= 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut buffer = self.buffer(0);
        ioctl(&self.file, DQBUF, &mut buffer)?;
        let mapped = self
            .buffers
            .get(buffer.index as usize)
            .ok_or(io::ErrorKind::InvalidData)?;
        let used = (buffer.bytesused as usize).min(mapped.length);
        let whole = self.stride * (self.height - 1) + self.width;
        let mut pixels = vec![0; self.width * self.height];
        if used >= whole {
            // SAFETY: `used` bytes of the mapping are the driver's picture.
            let data = unsafe { std::slice::from_raw_parts(mapped.at.cast::<u8>(), used) };
            for (y, row) in pixels.chunks_mut(self.width).enumerate() {
                row.copy_from_slice(&data[y * self.stride..][..self.width]);
            }
        }
        ioctl(&self.file, QBUF, &mut buffer)?;
        if used < whole {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Frame { width: self.width, height: self.height, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_are_the_kernels() {
        assert_eq!(QUERYCAP, 0x8068_5600);
        assert_eq!(ENUM_FMT, 0xc040_5602);
        assert_eq!(S_FMT, 0xc0d0_5605);
        assert_eq!(REQBUFS, 0xc014_5608);
        assert_eq!(QUERYBUF, 0xc058_5609);
        assert_eq!(QBUF, 0xc058_560f);
        assert_eq!(DQBUF, 0xc058_5611);
        assert_eq!(STREAMON, 0x4004_5612);
    }

    #[test]
    fn a_colour_camera_is_never_infrared() {
        let (yuyv, mjpg) = (u32::from_le_bytes(*b"YUYV"), u32::from_le_bytes(*b"MJPG"));
        assert_eq!(judge(&[GREY]), Sees::Infrared(true));
        assert_eq!(judge(&[DEEP_GREY[2]]), Sees::Infrared(false));
        for colour in [&[yuyv][..], &[mjpg, yuyv], &[GREY, yuyv]] {
            assert_eq!(judge(colour), Sees::Colour);
        }
        assert_eq!(judge(&[]), Sees::Nothing);
    }

    #[test]
    fn only_hardware_has_an_identity() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("nx-face-sys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let class = root.join("class");
        // A camera node `node` whose device sits at `at`, on `bus`.
        let make = |node: &str, at: &str, bus: &str| {
            let device = root.join(at);
            fs::create_dir_all(&device).unwrap();
            fs::create_dir_all(root.join("bus").join(bus)).unwrap();
            fs::create_dir_all(class.join(node)).unwrap();
            fs::write(class.join(node).join("name"), "IR camera\n").unwrap();
            symlink(root.join("bus").join(bus), device.join("subsystem")).unwrap();
            symlink(&device, class.join(node).join("device")).unwrap();
        };
        make("video0", "devices/usb1/1-1/1-1:1.0", "usb");
        fs::write(root.join("devices/usb1/1-1/idVendor"), "1234\n").unwrap();
        fs::write(root.join("devices/usb1/1-1/idProduct"), "abcd\n").unwrap();
        make("video1", "devices/platform/soc/cam.0", "platform");
        make("video2", "devices/virtual/loop", "platform");
        make("video3", "devices/other/thing", "hid");
        // As v4l2loopback: no device behind it at all.
        fs::create_dir_all(class.join("video4")).unwrap();
        let of = |node| identity(&class, node);
        assert_eq!(of("video0").as_deref(), Some("usb 1234:abcd "));
        assert_eq!(of("video1").as_deref(), Some("platform IR camera cam.0"));
        for made_up in ["video2", "video3", "video4"] {
            assert_eq!(of(made_up), None, "{made_up}");
        }
        // Named as the person knows it, not as the kernel cuts it short.
        fs::write(root.join("devices/usb1/1-1/product"), "Integrated Camera\n").unwrap();
        assert_eq!(name(&class, "video0"), "Integrated Camera");
        assert_eq!(name(&class, "video1"), "IR camera");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn no_camera_is_no_camera() {
        let none = System { dev: "/nonexistent".into(), sys: "/nonexistent".into() };
        assert_eq!(none.kind(), crate::face::Camera::None);
        assert!(Cameras::open(&none, "").is_err());
    }
}
