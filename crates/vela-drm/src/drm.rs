//! Vela, on the real panel.
//!
//! This module is only compiled on unix: it talks to `/dev/dri/*` and
//! `/dev/input/event*` through libc, so a Windows host has nothing to build.
//!
//! Jobs, in order of risk:
//!
//! * `--device`  print the probed DeviceSpec (properties, partitions, super). Read-only.
//! * `--probe`   read the card's connectors/modes and print them. Touches nothing.
//! * `--frame`   render into a dumb buffer, read it back, write a PNG. Proves the
//!   buffers and the pixel conversion without changing the display.
//! * `--run`     take the CRTC, put our frames on the panel, read volume/power keys,
//!   and restore the previous CRTC state on exit. This one *does* own the
//!   screen for as long as it runs, so SurfaceFlinger has to be stopped
//!   first (the shell wrapper does that).
//!
//! No libdrm, no drm-rs: the ioctls are hand-written against `linux/drm.h` so the
//! binary stays a single static file that can be pushed to a phone.

use std::fs::{File, OpenOptions};
use std::io;
use std::io::Write;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use libc::{c_int, c_void};
use vela_app::{App, Key, SystemCmd};

use crate::probe;
use vela_core::tokens::{SCREEN_H, SCREEN_W};
use vela_core::{Lang, Level};
use vela_ui::{screens, Act, Fonts};

// ---------------------------------------------------------------- DRM structs

const DRM_IOCTL_MODE_GETRESOURCES: u32 = 0xA0;
const DRM_IOCTL_MODE_GETCRTC: u32 = 0xA1;
const DRM_IOCTL_MODE_SETCRTC: u32 = 0xA2;
const DRM_IOCTL_MODE_GETENCODER: u32 = 0xA6;
const DRM_IOCTL_MODE_GETCONNECTOR: u32 = 0xA7;
const DRM_IOCTL_MODE_ADDFB: u32 = 0xAE;
const DRM_IOCTL_MODE_DIRTYFB: u32 = 0xB1;
const DRM_IOCTL_MODE_CREATE_DUMB: u32 = 0xB2;
const DRM_IOCTL_MODE_MAP_DUMB: u32 = 0xB3;
const DRM_IOCTL_SET_MASTER: libc::Ioctl = ((b'd' as u64) << 8 | 0x1e) as libc::Ioctl;
const DRM_IOCTL_DROP_MASTER: libc::Ioctl = ((b'd' as u64) << 8 | 0x1f) as libc::Ioctl;

const DRM_MODE_CONNECTED: u32 = 1;
const DRM_MODE_TYPE_PREFERRED: u32 = 1 << 3;
const DRM_MODE_CONNECTOR_VIRTUAL: u32 = 15;
const DRM_MODE_CONNECTOR_WRITEBACK: u32 = 20;

/// `_IOWR('d', nr, struct)`. `libc::Ioctl` follows the platform ABI: it is
/// `c_ulong` on glibc and `c_int` on musl/Android.
fn iowr(nr: u32, size: usize) -> libc::Ioctl {
    ((3u64 << 30) | ((size as u64) << 16) | ((b'd' as u64) << 8) | nr as u64) as libc::Ioctl
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct CardRes {
    fb_id_ptr: u64,
    crtc_id_ptr: u64,
    connector_id_ptr: u64,
    encoder_id_ptr: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_connectors: u32,
    count_encoders: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct ModeInfo {
    clock: u32,
    hdisplay: u16,
    hsync_start: u16,
    hsync_end: u16,
    htotal: u16,
    hskew: u16,
    vdisplay: u16,
    vsync_start: u16,
    vsync_end: u16,
    vtotal: u16,
    vscan: u16,
    vrefresh: u32,
    flags: u32,
    kind: u32,
    name: [u8; 32],
}

impl ModeInfo {
    fn label(&self) -> String {
        let name = self
            .name
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as char)
            .collect::<String>();
        format!(
            "{}x{}@{} {}",
            self.hdisplay,
            self.vdisplay,
            self.vrefresh,
            name.trim()
        )
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct GetConnector {
    encoders_ptr: u64,
    modes_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    count_modes: u32,
    count_props: u32,
    count_encoders: u32,
    encoder_id: u32,
    connector_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_width: u32,
    mm_height: u32,
    subpixel: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct GetEncoder {
    encoder_id: u32,
    encoder_type: u32,
    crtc_id: u32,
    possible_crtcs: u32,
    possible_clones: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct CreateDumb {
    height: u32,
    width: u32,
    bpp: u32,
    flags: u32,
    handle: u32,
    pitch: u32,
    size: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MapDumb {
    handle: u32,
    pad: u32,
    offset: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FbCmd {
    fb_id: u32,
    width: u32,
    height: u32,
    pitch: u32,
    bpp: u32,
    depth: u32,
    handle: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FbDirty {
    fb_id: u32,
    flags: u32,
    color: u32,
    num_clips: u32,
    clips_ptr: u64,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Crtc {
    set_connectors_ptr: u64,
    count_connectors: u32,
    crtc_id: u32,
    fb_id: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    mode: ModeInfo,
}

fn ioctl<T>(fd: RawFd, nr: u32, arg: &mut T) -> io::Result<()> {
    let ptr = arg as *mut T as *mut c_void;
    let rc = unsafe { libc::ioctl(fd, iowr(nr, std::mem::size_of::<T>()), ptr) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// ------------------------------------------------------- handing the panel back

/// Everything a signal handler needs to restore the CRTC without unwinding.
struct RestoreState {
    fd: RawFd,
    connector: u32,
    crtc_id: u32,
    saved: Crtc,
}

static RESTORE: AtomicPtr<RestoreState> = AtomicPtr::new(std::ptr::null_mut());

extern "C" fn restore_on_signal(sig: c_int) {
    let ptr = RESTORE.load(Ordering::SeqCst);
    if !ptr.is_null() {
        // The state is intentionally never freed: a second signal can arrive
        // while the process is already leaving, and the handler must not touch
        // freed memory.
        let st = unsafe { &*ptr };
        let mut connectors = [st.connector];
        let mut crtc = Crtc {
            set_connectors_ptr: connectors.as_mut_ptr() as u64,
            count_connectors: 1,
            ..st.saved
        };
        crtc.crtc_id = st.crtc_id;
        unsafe {
            libc::ioctl(
                st.fd,
                iowr(DRM_IOCTL_MODE_SETCRTC, std::mem::size_of::<Crtc>()),
                &mut crtc as *mut Crtc as *mut c_void,
            );
        }
    }
    // A signal handler returns into the interrupted code by default; after the
    // panel is back, the process still has to end.
    unsafe { libc::_exit(128 + sig) };
}

fn arm_restore(drm: &Drm, saved: Crtc) {
    let state = Box::new(RestoreState {
        fd: drm.file.as_raw_fd(),
        connector: drm.connector,
        crtc_id: drm.crtc,
        saved,
    });
    RESTORE.store(Box::into_raw(state), Ordering::SeqCst);
    for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe {
            libc::signal(sig, restore_on_signal as *const () as libc::sighandler_t);
        }
    }
}

fn disarm_restore() {
    RESTORE.store(std::ptr::null_mut(), Ordering::SeqCst);
}

/// Restores the CRTC on normal return, `?`/panic unwinding, or a caught panic.
/// Signals are handled separately because they do not unwind.
struct CrtcGuard<'a> {
    drm: &'a Drm,
    saved: Crtc,
    armed: bool,
    restored: bool,
}

impl<'a> CrtcGuard<'a> {
    fn new(drm: &'a Drm, saved: Crtc) -> Self {
        Self {
            drm,
            saved,
            armed: false,
            restored: false,
        }
    }

    fn arm(&mut self) {
        arm_restore(self.drm, self.saved);
        self.armed = true;
    }

    fn restore(&mut self) {
        if self.restored {
            return;
        }
        self.drm.restore(&self.saved);
        self.restored = true;
        if self.armed {
            disarm_restore();
        }
    }
}

impl Drop for CrtcGuard<'_> {
    fn drop(&mut self) {
        self.restore();
    }
}

// ------------------------------------------------------------------ the card

pub struct Drm {
    file: File,
    pub connector: u32,
    pub crtc: u32,
    pub mode: ModeInfo,
    pub crtc_ids: Vec<u32>,
}

impl Drm {
    fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut res = CardRes::default();
        ioctl(file.as_raw_fd(), DRM_IOCTL_MODE_GETRESOURCES, &mut res)?;

        let mut crtc_ids = vec![0u32; res.count_crtcs as usize];
        let mut connector_ids = vec![0u32; res.count_connectors as usize];
        let mut res = CardRes {
            crtc_id_ptr: crtc_ids.as_mut_ptr() as u64,
            connector_id_ptr: connector_ids.as_mut_ptr() as u64,
            count_crtcs: crtc_ids.len() as u32,
            count_connectors: connector_ids.len() as u32,
            ..Default::default()
        };
        ioctl(file.as_raw_fd(), DRM_IOCTL_MODE_GETRESOURCES, &mut res)?;

        for cid in connector_ids {
            let mut probe = GetConnector {
                connector_id: cid,
                ..Default::default()
            };
            if ioctl(file.as_raw_fd(), DRM_IOCTL_MODE_GETCONNECTOR, &mut probe).is_err() {
                continue;
            }
            if probe.connection != DRM_MODE_CONNECTED || probe.count_modes == 0 {
                continue;
            }
            // the virtual connector is a test surface, not the phone panel
            if probe.connector_type == DRM_MODE_CONNECTOR_VIRTUAL
                || probe.connector_type == DRM_MODE_CONNECTOR_WRITEBACK
            {
                continue;
            }
            let mut modes = vec![ModeInfo::default(); probe.count_modes as usize];
            let mut get = GetConnector {
                connector_id: cid,
                modes_ptr: modes.as_mut_ptr() as u64,
                count_modes: modes.len() as u32,
                ..Default::default()
            };
            ioctl(file.as_raw_fd(), DRM_IOCTL_MODE_GETCONNECTOR, &mut get)?;

            // Prefer the mode the panel advertises as preferred, else the largest.
            let mut best = modes[0];
            for m in &modes {
                if m.kind & DRM_MODE_TYPE_PREFERRED != 0 {
                    best = *m;
                    break;
                }
                if (m.hdisplay as u64 * m.vdisplay as u64)
                    > (best.hdisplay as u64 * best.vdisplay as u64)
                {
                    best = *m;
                }
            }

            let crtc = if get.encoder_id != 0 {
                let mut enc = GetEncoder {
                    encoder_id: get.encoder_id,
                    ..Default::default()
                };
                ioctl(file.as_raw_fd(), DRM_IOCTL_MODE_GETENCODER, &mut enc)?;
                if enc.crtc_id != 0 {
                    enc.crtc_id
                } else if let Some(id) =
                    first_bit(enc.possible_crtcs).and_then(|i| crtc_ids.get(i as usize))
                {
                    *id
                } else {
                    crtc_ids[0]
                }
            } else {
                crtc_ids[0]
            };

            return Ok(Drm {
                file,
                connector: cid,
                crtc,
                mode: best,
                crtc_ids,
            });
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no connected connector with a mode",
        ))
    }

    /// Allocate a dumb buffer, map it, and register it as a framebuffer.
    fn create_fb(&self, width: u32, height: u32) -> io::Result<(u32, u32, u64, *mut u8)> {
        let mut dumb = CreateDumb {
            width,
            height,
            bpp: 32,
            ..Default::default()
        };
        ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_CREATE_DUMB, &mut dumb)?;

        let mut map = MapDumb {
            handle: dumb.handle,
            ..Default::default()
        };
        ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_MAP_DUMB, &mut map)?;

        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                dumb.size as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                self.file.as_raw_fd(),
                map.offset as libc::off_t,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }

        let mut fb = FbCmd {
            width,
            height,
            pitch: dumb.pitch,
            bpp: 32,
            depth: 24,
            handle: dumb.handle,
            ..Default::default()
        };
        ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_ADDFB, &mut fb)?;
        Ok((fb.fb_id, dumb.pitch, dumb.size, ptr as *mut u8))
    }

    fn save_crtc(&self) -> Option<Crtc> {
        let mut crtc = Crtc {
            crtc_id: self.crtc,
            ..Default::default()
        };
        ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_GETCRTC, &mut crtc)
            .ok()
            .map(|_| crtc)
    }

    fn dirty_fb(&self, fb_id: u32) {
        let mut dirty = FbDirty {
            fb_id,
            ..Default::default()
        };
        let _ = ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_DIRTYFB, &mut dirty);
    }

    fn set_master(&self) -> io::Result<()> {
        let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), DRM_IOCTL_SET_MASTER) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn drop_master(&self) {
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), DRM_IOCTL_DROP_MASTER);
        }
    }

    fn set_crtc(&self, fb_id: u32, mode: &ModeInfo) -> io::Result<()> {
        let mut connectors = [self.connector];
        let mut crtc = Crtc {
            set_connectors_ptr: connectors.as_mut_ptr() as u64,
            count_connectors: 1,
            crtc_id: self.crtc,
            fb_id,
            mode_valid: 1,
            mode: *mode,
            ..Default::default()
        };
        ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_SETCRTC, &mut crtc)
    }

    fn restore(&self, saved: &Crtc) {
        let mut connectors = [self.connector];
        let mut crtc = Crtc {
            set_connectors_ptr: connectors.as_mut_ptr() as u64,
            count_connectors: 1,
            ..*saved
        };
        crtc.crtc_id = self.crtc;
        let _ = ioctl(self.file.as_raw_fd(), DRM_IOCTL_MODE_SETCRTC, &mut crtc);
    }
}

fn first_bit(mask: u32) -> Option<u32> {
    (0..32).find(|i| mask & (1 << i) != 0)
}

// ------------------------------------------------------------------ painting

/// XRGB8888 copy, honouring the pitch the kernel gave us.
fn blit(dst: *mut u8, pitch: u32, width: u32, height: u32, rgba: &[u8]) {
    for y in 0..height as usize {
        let row = unsafe { dst.add(y * pitch as usize) };
        let src = &rgba[y * width as usize * 4..(y + 1) * width as usize * 4];
        for x in 0..width as usize {
            let i = x * 4;
            unsafe {
                *row.add(i) = src[i + 2];
                *row.add(i + 1) = src[i + 1];
                *row.add(i + 2) = src[i];
                *row.add(i + 3) = 0xFF;
            }
        }
    }
}

fn save_fb(ptr: *const u8, pitch: u32, width: u32, height: u32, out: &str) {
    let mut back = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        for x in 0..width as usize {
            unsafe {
                let p = ptr.add(y * pitch as usize + x * 4);
                let i = (y * width as usize + x) * 4;
                back[i] = *p.add(2);
                back[i + 1] = *p.add(1);
                back[i + 2] = *p;
                back[i + 3] = 0xFF;
            }
        }
    }
    let Some(size) = vela_ui::canvas::IntSize::from_wh(width, height) else {
        eprintln!("vela: frame buffer says {width}x{height}, nothing to save");
        return;
    };
    let Some(pixmap) = vela_ui::canvas::Pixmap::from_vec(back, size) else {
        eprintln!("vela: frame buffer pixels do not fit {width}x{height}");
        return;
    };
    if let Err(e) = pixmap.save_png(Path::new(out)) {
        eprintln!("vela: save run frame {out}: {e}");
    }
}

fn render(app: &App, fonts: &Fonts, width: u32, height: u32) -> Vec<u8> {
    let scale = (height as f32 / 800.0).clamp(1.0, 4.0);
    let canvas = match screens::render(app.page, &app.st, app.lang, scale, fonts) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("vela: render {}: {e}", app.page);
            std::process::exit(2);
        }
    };
    let px = &canvas.pixmap;
    let (w, h) = (px.width() as u32, px.height() as u32);
    if (w, h) == (width, height) {
        return px.data().to_vec();
    }
    // the panel is not exactly 360x800 dp at this scale: centre the frame
    let mut out = vec![0u8; width as usize * height as usize * 4];
    let dx = ((width as i64 - w as i64) / 2).max(0) as usize;
    let dy = ((height as i64 - h as i64) / 2).max(0) as usize;
    for y in 0..h as usize {
        let ty = y + dy;
        if ty >= height as usize {
            break;
        }
        let src = &px.data()[y * w as usize * 4..(y + 1) * w as usize * 4];
        let dst =
            &mut out[(ty * width as usize + dx) * 4..(ty * width as usize + dx) * 4 + src.len()];
        dst.copy_from_slice(src);
    }
    out
}

// --------------------------------------------------------------------- keys

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_TOUCH: u16 = 0x14a;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
// 老式单点触摸面板只报 ABS_X/ABS_Y，没有 MT 轴。真机上两块面板都遇到过，
// 所以两条路都要能读，不能只认 MT。
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct InputAbsinfo {
    value: i32,
    min: i32,
    max: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

fn eviocgabs(axis: u16) -> libc::Ioctl {
    // _IOR('E', 0x40 + axis, struct input_absinfo); use libc's target-specific
    // request type because glibc and musl expose different ioctl ABIs.
    ((2u64 << 30) | (24u64 << 16) | ((b'E' as u64) << 8) | (0x40 + axis as u64)) as libc::Ioctl
}

fn eviocgname(len: usize) -> libc::Ioctl {
    // _IOC(_IOC_READ, 'E', 0x06, len): the device name, which is the only way
    // to tell a touchscreen from a power button in a log
    ((2u64 << 30) | ((len as u64) << 16) | ((b'E' as u64) << 8) | 0x06) as libc::Ioctl
}

const UI_SET_EVBIT: libc::Ioctl = 0x40045564u32 as libc::Ioctl; // _IOW('U', 100, int)
const UI_SET_KEYBIT: libc::Ioctl = 0x40045565u32 as libc::Ioctl; // _IOW('U', 101, int)
const UI_SET_ABSBIT: libc::Ioctl = 0x40045567u32 as libc::Ioctl; // _IOW('U', 103, int)
const UI_ABS_SETUP: libc::Ioctl = 0x401c5504u32 as libc::Ioctl; // _IOW('U', 4, struct uinput_abs_setup)
const UI_DEV_SETUP: libc::Ioctl = 0x405c5503u32 as libc::Ioctl; // _IOW('U', 3, struct uinput_setup)
const UI_DEV_CREATE: libc::Ioctl = 0x5501; // _IO('U', 1)

#[repr(C)]
#[derive(Default)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
struct UinputAbsSetup {
    code: u16,
    pad: u16,
    info: InputAbsinfo,
}

#[repr(C)]
struct RawEvent {
    sec: i64,
    usec: i64,
    kind: u16,
    code: u16,
    value: i32,
}

struct UinputTouch {
    file: File,
}

impl UinputTouch {
    fn create() -> Option<Self> {
        let file = OpenOptions::new().write(true).open("/dev/uinput").ok()?;
        let fd = file.as_raw_fd();
        unsafe {
            for kind in [EV_SYN, EV_KEY, EV_ABS] {
                libc::ioctl(fd, UI_SET_EVBIT, kind as c_int);
            }
            libc::ioctl(fd, UI_SET_KEYBIT, BTN_TOUCH as c_int);
            let mut name = [0u8; 80];
            let label = b"vela-uinput";
            name[..label.len()].copy_from_slice(label);
            let setup = UinputSetup {
                id: InputId::default(),
                name,
                ff_effects_max: 0,
            };
            libc::ioctl(fd, UI_DEV_SETUP, &setup as *const _ as *mut c_void);
            for axis in [ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_TRACKING_ID] {
                libc::ioctl(fd, UI_SET_ABSBIT, axis as c_int);
            }
            let setup = |axis: u16, max: i32| {
                let s = UinputAbsSetup {
                    code: axis,
                    pad: 0,
                    info: InputAbsinfo {
                        value: 0,
                        min: 0,
                        max,
                        fuzz: 0,
                        flat: 0,
                        resolution: 0,
                    },
                };
                libc::ioctl(fd, UI_ABS_SETUP, &s as *const _ as *mut c_void);
            };
            setup(ABS_MT_POSITION_X, 1439);
            setup(ABS_MT_POSITION_Y, 3199);
            setup(ABS_MT_TRACKING_ID, 65535);
            if libc::ioctl(fd, UI_DEV_CREATE) != 0 {
                return None;
            }
        }
        std::thread::sleep(Duration::from_millis(300));
        Some(Self { file })
    }

    fn send_tap(&mut self, x: i32, y: i32) {
        let events = [
            (EV_ABS, ABS_MT_TRACKING_ID, 1),
            (EV_ABS, ABS_MT_POSITION_X, x),
            (EV_ABS, ABS_MT_POSITION_Y, y),
            (EV_KEY, BTN_TOUCH, 1),
            (EV_SYN, 0, 0),
            (EV_KEY, BTN_TOUCH, 0),
            (EV_SYN, 0, 0),
        ];
        for (kind, code, value) in events {
            let event = RawEvent {
                sec: 0,
                usec: 0,
                kind,
                code,
                value,
            };
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    &event as *const RawEvent as *const u8,
                    std::mem::size_of::<RawEvent>(),
                )
            };
            if self.file.write_all(bytes).is_err() {
                return;
            }
        }
        let _ = self.file.flush();
    }
}

struct TouchState {
    x: (i32, i32),
    y: (i32, i32),
    last_x: i32,
    last_y: i32,
    down: bool,
    has_btn_touch: bool,
    enabled: bool,
    /// 这块面板只报 ABS_X/ABS_Y（没有 MT 轴）。
    single: bool,
}

impl TouchState {
    fn for_fd(fd: RawFd) -> Self {
        let (mut x, mut y) = (InputAbsinfo::default(), InputAbsinfo::default());
        let (rx, ry) = unsafe {
            (
                libc::ioctl(fd, eviocgabs(ABS_MT_POSITION_X), &mut x),
                libc::ioctl(fd, eviocgabs(ABS_MT_POSITION_Y), &mut y),
            )
        };
        let mut single = false;
        if !(rx == 0 && ry == 0 && x.max > x.min && y.max > y.min) {
            let (sx, sy) = unsafe {
                (
                    libc::ioctl(fd, eviocgabs(ABS_X), &mut x),
                    libc::ioctl(fd, eviocgabs(ABS_Y), &mut y),
                )
            };
            single = sx == 0 && sy == 0 && x.max > x.min && y.max > y.min;
        }
        Self {
            x: (x.min, x.max),
            y: (y.min, y.max),
            last_x: 0,
            last_y: 0,
            down: false,
            has_btn_touch: false,
            enabled: (rx == 0 && ry == 0 && x.max > x.min && y.max > y.min) || single,
            single,
        }
    }

    fn tap(&self) -> Option<(f32, f32)> {
        if !self.enabled {
            return None;
        }
        let nx = (self.last_x - self.x.0).clamp(0, self.x.1 - self.x.0) as f32
            / (self.x.1 - self.x.0) as f32;
        let ny = (self.last_y - self.y.0).clamp(0, self.y.1 - self.y.0) as f32
            / (self.y.1 - self.y.0) as f32;
        Some((nx * SCREEN_W, ny * SCREEN_H))
    }
}

enum InputEvent {
    Key(Key),
    Tap(f32, f32),
}

/// The kernel's name for an input device, or an empty string.
fn device_name(fd: RawFd) -> String {
    let mut buf = [0u8; 64];
    let rc = unsafe { libc::ioctl(fd, eviocgname(buf.len()), buf.as_mut_ptr()) };
    if rc < 0 {
        return String::new();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

struct InputDev {
    file: File,
    path: String,
    touch: TouchState,
}

impl InputDev {
    fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }
}

struct Keys {
    devs: Vec<InputDev>,
    /// Re-scans done so far; a node that never shows up is not worth asking for
    /// on every frame until the end of the session.
    scans: u8,
}

impl Keys {
    fn open(debug: bool) -> Self {
        let mut keys = Keys {
            devs: Vec::new(),
            scans: 0,
        };
        keys.scan(debug);
        keys
    }

    fn scan(&mut self, debug: bool) {
        for i in 0..32 {
            let path = format!("/dev/input/event{i}");
            // one fd per node: opening a path twice costs a second fd and the
            // second copy never dedupes, so the list only ever grows
            if self.devs.iter().any(|held| held.path == path) {
                continue;
            }
            let Ok(file) = OpenOptions::new().read(true).open(&path) else {
                continue;
            };
            let touch = TouchState::for_fd(file.as_raw_fd());
            kmsg(&format!(
                "input: opened {path} name={:?} touch={}",
                device_name(file.as_raw_fd()),
                touch.enabled
            ));
            if debug {
                eprintln!(
                    "vela: input {path} name={:?} touch={} x={:?} y={:?}",
                    device_name(file.as_raw_fd()),
                    touch.enabled,
                    touch.x,
                    touch.y
                );
            }
            self.devs.push(InputDev { file, path, touch });
        }
    }

    /// How many of the opened devices reported a touch axis.
    fn touches(&self) -> usize {
        self.devs.iter().filter(|dev| dev.touch.enabled).count()
    }

    /// Started from `init` Vela comes up before ueventd has finished creating
    /// `/dev/input/event*` on some builds, and a scanner that only looks once
    /// then stays blind for the whole session. A node that opened but reported
    /// no axis is retried too: a driver can finish probing after the open.
    fn rescan(&mut self, debug: bool) {
        if self.scans >= 60 {
            return;
        }
        self.scans += 1;
        for i in 0..self.devs.len() {
            if self.devs[i].touch.enabled {
                continue;
            }
            let path = self.devs[i].path.clone();
            let Ok(file) = OpenOptions::new().read(true).open(&path) else {
                continue;
            };
            let touch = TouchState::for_fd(file.as_raw_fd());
            if !touch.enabled {
                continue;
            }
            if debug {
                eprintln!("vela: input {path} became a touch device");
            }
            self.devs[i] = InputDev { file, path, touch };
        }
        let before = self.devs.len();
        self.scan(debug);
        if debug && self.devs.len() != before {
            eprintln!(
                "vela: input rescan {} -> {} device(s), {} touch",
                before,
                self.devs.len(),
                self.touches()
            );
        }
    }

    fn poll(&mut self, timeout: Duration) -> Vec<InputEvent> {
        if self.devs.is_empty() {
            std::thread::sleep(timeout);
            return Vec::new();
        }
        let mut pollfds: Vec<libc::pollfd> = self
            .devs
            .iter()
            .map(|dev| libc::pollfd {
                fd: dev.fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let ms = timeout.as_millis() as c_int;
        let rc = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, ms) };
        if rc <= 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, p) in pollfds.iter().enumerate() {
            if p.revents & libc::POLLIN == 0 {
                continue;
            }
            let dev = &mut self.devs[i];
            let fd = dev.fd();
            let touch = &mut dev.touch;
            let mut buf = [0u8; 24 * 16];
            let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut c_void, buf.len()) };
            if n <= 0 {
                continue;
            }
            for chunk in buf[..n as usize].as_chunks::<24>().0 {
                let kind = u16::from_ne_bytes([chunk[16], chunk[17]]);
                let code = u16::from_ne_bytes([chunk[18], chunk[19]]);
                let value = i32::from_ne_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
                if kind == EV_ABS {
                    match code {
                        ABS_MT_POSITION_X => touch.last_x = value,
                        ABS_MT_POSITION_Y => touch.last_y = value,
                        ABS_X if touch.single => touch.last_x = value,
                        ABS_Y if touch.single => touch.last_y = value,
                        ABS_MT_TRACKING_ID => {
                            if value >= 0 {
                                touch.down = true;
                            } else if !touch.has_btn_touch && touch.down {
                                touch.down = false;
                                if let Some((x, y)) = touch.tap() {
                                    out.push(InputEvent::Tap(x, y));
                                }
                            }
                        }
                        _ => {}
                    }
                } else if kind == EV_KEY {
                    if code == BTN_TOUCH {
                        touch.has_btn_touch = true;
                        if value != 0 {
                            touch.down = true;
                        } else if touch.down {
                            touch.down = false;
                            if let Some((x, y)) = touch.tap() {
                                out.push(InputEvent::Tap(x, y));
                            }
                        }
                    } else if value == 1 {
                        match code {
                            115 => out.push(InputEvent::Key(Key::Up)),
                            114 => out.push(InputEvent::Key(Key::Down)),
                            116 | 28 => out.push(InputEvent::Key(Key::Enter)),
                            _ => {}
                        }
                    }
                } else if kind == EV_SYN {
                    // coordinates arrive before SYN_REPORT; nothing to do yet
                }
            }
        }
        out
    }
}

// --------------------------------------------------------------------- main

fn find_card() -> Option<PathBuf> {
    for i in 0..4 {
        let p = PathBuf::from(format!("/dev/dri/card{i}"));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// One line into the kernel log. A recovery boot has no terminal and often no
/// adb, so `dmesg` is the only place a failure can be read back from.
fn kmsg(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open("/dev/kmsg") {
        let _ = writeln!(f, "vela-drm: {line}");
    }
    // The kernel log dies with the reboot, and stopping the stock recovery takes
    // adbd with it, so a failure on this screen is only readable tomorrow if it
    // also lands on a partition that outlives the boot.
    for candidate in [
        "/metadata/vela/vela.log",
        "/tmp/vela.log",
        "/data/local/tmp/vela.log",
    ] {
        if let Some(parent) = std::path::Path::new(candidate).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(candidate)
        {
            let _ = writeln!(f, "vela-drm: {line}");
            break;
        }
    }
}

/// Put the panel backlight where a person can read it.
///
/// A recovery that takes the panel from another program can inherit a backlight
/// of a few nits, which looks exactly like a dead screen. The panel is ours
/// now, so the brightness is too.
fn backlight_up() {
    let Ok(dir) = std::fs::read_dir("/sys/class/backlight") else {
        return;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        let max = std::fs::read_to_string(path.join("max_brightness"))
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if max == 0 {
            continue;
        }
        // leave headroom: the top of the range clips on this panel
        let want = max * 8 / 10;
        let current = std::fs::read_to_string(path.join("brightness"))
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        if current >= want / 2 {
            continue;
        }
        if std::fs::write(path.join("brightness"), want.to_string()).is_ok() {
            kmsg(&format!(
                "backlight {} {} -> {}",
                path.display(),
                current,
                want
            ));
        }
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    kmsg(&format!("start args={}", args.join(" ")));
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let value = |flag: &str| -> Option<String> {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1).cloned())
    };

    // read-only probe: no DRM open, no panel takeover
    if has("--device") {
        let d = probe::device_spec();
        println!("{} · {} · {} · {}", d.model, d.codename, d.soc, d.firmware);
        println!(
            "slot {} · {} slots · VABC {} · AVB {} · FBE {}",
            d.active_slot, d.slots, d.virtual_ab, d.avb, d.fbe
        );
        println!(
            "boot {}/{} · vbmeta {} · super {} free · data {} free · {} partitions ({} logical)",
            d.boot_count,
            d.max_boot_count,
            d.vbmeta_flags
                .map(|flags| format!("0x{flags:x}"))
                .unwrap_or_else(|| "?".to_string()),
            vela_core::human_size(d.super_free),
            vela_core::human_size(d.data_free),
            d.partitions.len(),
            d.partitions.iter().filter(|p| p.logical).count()
        );
        let logical: Vec<String> = d
            .partitions
            .iter()
            .filter(|p| p.logical)
            .map(|p| format!("{}:{}", p.name, p.fs.as_deref().unwrap_or("?")))
            .collect();
        println!("logical {}", logical.join(" "));
        return;
    }

    if has("--runtime") {
        let rt = probe::runtime();
        println!("codename {:?} · slot {:?}", rt.codename, rt.slot);
        println!(
            "battery {:?}% · temp {:?}°C · charging {:?}",
            rt.battery, rt.temp_c, rt.charging
        );
        println!(
            "data {:?} / {:?} · ram {:?} / {:?} · uptime {:?}",
            rt.storage_free, rt.storage_total, rt.ram_used, rt.ram_total, rt.uptime
        );
        println!("dsu {:?}", rt.dsu);
        println!("wifi {:?}", rt.wifi);
        return;
    }

    // 只读地把 /data 解开并把每一步打印出来：recovery 启动时走的是同一份代码。
    if has("--open-data") {
        match vela_host::fbe::open_data(vela_host::fbe::Stage::Map) {
            Ok(report) => {
                for line in report.lines() {
                    println!("{line}");
                }
                println!("卷密钥 blob {} 字节", report.sealed.len());
                println!("内核材料 {} 字节", report.material.len());
            }
            Err(why) => {
                println!("{}", why.zh());
                std::process::exit(1);
            }
        }
        return;
    }

    if has("--apply-worker") {
        let Some(path) = value("--apply-worker") else {
            eprintln!("vela: --apply-worker needs an image path");
            std::process::exit(2);
        };
        std::process::exit(match probe::run_apply_worker(&path) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("apply worker: {e}");
                2
            }
        });
    }

    if has("--recipe-worker") {
        let Some(path) = value("--recipe-worker") else {
            eprintln!("vela: --recipe-worker needs a recipe path");
            std::process::exit(2);
        };
        std::process::exit(match probe::run_recipe_worker(&path) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("recipe worker: {e}");
                2
            }
        });
    }

    if has("--fetch-worker") {
        let Some(index) = value("--fetch-worker").and_then(|v| v.parse::<usize>().ok()) else {
            eprintln!("vela: --fetch-worker needs a queue index");
            std::process::exit(2);
        };
        std::process::exit(match probe::run_fetch_worker(index) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("fetch worker: {e}");
                2
            }
        });
    }

    if has("--apply-background") {
        let Some(path) = value("--apply-background") else {
            eprintln!("vela: --apply-background needs an image path");
            std::process::exit(2);
        };
        match probe::spawn_apply_worker(&path) {
            Ok(()) => println!("background apply started"),
            Err(e) => {
                eprintln!("background apply failed to start: {e}");
                std::process::exit(2);
            }
        }
        return;
    }

    if has("--fsck") {
        let Some(name) = value("--fsck") else {
            eprintln!("vela: --fsck needs a partition name or a block device path");
            std::process::exit(2);
        };
        let repair = has("--repair");
        // a bare device path is allowed for loop copies and the like; the
        // filesystem is then read off the header unless --fs says otherwise
        let (device, fs, label, mounted) = if name.starts_with('/') {
            let path = std::path::Path::new(&name);
            let detected = value("--fs").or_else(|| probe::block_fs(path).map(|f| f.to_string()));
            let Some(fs) = detected else {
                eprintln!("vela: cannot tell which filesystem {name} holds; pass --fs");
                std::process::exit(2);
            };
            (name.clone(), fs, name.clone(), false)
        } else {
            let targets = probe::fsck_targets();
            let Some(target) = targets.iter().find(|t| t.name == name) else {
                eprintln!("vela: no filesystem named {name} on this device");
                for t in targets.iter() {
                    eprintln!(
                        "  {:<16} {:<5} {}{}",
                        t.name,
                        t.fs,
                        t.device,
                        if t.mounted { " (mounted)" } else { "" }
                    );
                }
                std::process::exit(2);
            };
            (
                target.device.clone(),
                target.fs.clone(),
                target.name.clone(),
                target.mounted,
            )
        };
        if mounted {
            eprintln!("vela: {label} is mounted; nothing may touch it");
            std::process::exit(2);
        }
        if let Err(e) = probe::spawn_fsck(&device, &fs, repair) {
            eprintln!("fsck refused: {e}");
            std::process::exit(2);
        }
        let started = std::time::Instant::now();
        loop {
            if let Some(result) = probe::poll_fsck() {
                match result {
                    Ok((code, lines)) => {
                        for line in lines.iter() {
                            println!("{line}");
                        }
                        println!(
                            "fsck {} · {} · exit {code} · {:.1} s",
                            label,
                            if repair { "repair" } else { "read-only" },
                            started.elapsed().as_secs_f32()
                        );
                        std::process::exit(if code == 0 { 0 } else { 3 });
                    }
                    Err(e) => {
                        eprintln!("fsck failed: {e}");
                        std::process::exit(2);
                    }
                }
            }
            if started.elapsed().as_secs() > 300 {
                eprintln!("fsck: no answer after 300 s");
                std::process::exit(2);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    if has("--report") {
        let json = has("--json");
        let lang = match value("--lang").as_deref() {
            Some("en") => Lang::En,
            _ => Lang::Zh,
        };
        let mut app = App::with_device(probe::device_spec());
        app.apply_runtime(&probe::runtime());
        let text = if json {
            vela_app::live::triage_json(&app.st, lang)
        } else {
            vela_app::live::triage_markdown(&app.st, lang)
        };
        // no path means "where the UI puts it", so this flag proves the same
        // writer the button uses instead of a parallel one
        let placed = match value("--report") {
            Some(out) => match std::fs::write(&out, text.as_bytes()) {
                Ok(()) => Ok((out, text.len() as u64)),
                Err(e) => Err(format!("write {out}: {e}")),
            },
            None => probe::save_report("triage", &text),
        };
        match placed {
            Ok((path, bytes)) => println!("report · {bytes} bytes → {path}"),
            Err(e) => {
                eprintln!("vela: {e}");
                std::process::exit(2);
            }
        }
        return;
    }

    if has("--apply-package") {
        let Some(path) = value("--apply-package") else {
            eprintln!("vela: --apply-package needs an image path");
            std::process::exit(2);
        };
        let dev = probe::device_spec();
        let layout = probe::super_layout();
        match probe::apply_package(&path, &dev, layout.as_ref(), None) {
            Ok(line) => println!("written: {line}"),
            Err(e) => {
                eprintln!("apply refused/failed: {e}");
                std::process::exit(2);
            }
        }
        return;
    }

    if has("--dsu-install") {
        let Some(path) = value("--dsu-install") else {
            eprintln!("vela: --dsu-install needs an image path");
            std::process::exit(2);
        };
        match probe::execute(SystemCmd::DsuInstall(path)) {
            Ok(()) => println!("background DSU install started"),
            Err(e) => {
                eprintln!("DSU install refused: {e}");
                std::process::exit(2);
            }
        }
        return;
    }

    if has("--dsu-enable")
        || has("--dsu-boot")
        || has("--dsu-disable")
        || has("--dsu-wipe")
        || has("--reboot")
    {
        let cmd = if has("--dsu-enable") {
            SystemCmd::DsuEnableOnce
        } else if has("--dsu-boot") {
            SystemCmd::DsuBootOnce
        } else if has("--dsu-disable") {
            SystemCmd::DsuDisable
        } else if has("--dsu-wipe") {
            SystemCmd::DsuWipe
        } else {
            SystemCmd::Reboot
        };
        match probe::execute(cmd) {
            Ok(()) => println!("dsu command ok"),
            Err(e) => {
                eprintln!("dsu command failed: {e}");
                std::process::exit(2);
            }
        }
        return;
    }

    let Some(card) = find_card() else {
        kmsg("no /dev/dri/card* — this device has no KMS node");
        eprintln!("vela: no /dev/dri/card* — this device has no KMS node");
        std::process::exit(2);
    };
    kmsg(&format!("card {}", card.display()));

    let drm = match Drm::open(&card) {
        Ok(d) => d,
        Err(e) => {
            kmsg(&format!("drm open failed: {}: {e}", card.display()));
            eprintln!("vela: {}: {e}", card.display());
            std::process::exit(2);
        }
    };
    kmsg(&format!(
        "drm ok: connector {} crtc {} mode {}",
        drm.connector,
        drm.crtc,
        drm.mode.label()
    ));

    if has("--probe") || (!has("--run") && !has("--frame")) {
        println!("card      {}", card.display());
        println!("connector {}", drm.connector);
        println!("crtc      {} (available {:?})", drm.crtc, drm.crtc_ids);
        println!("mode      {}", drm.mode.label());
        println!("pixels    {}x{}", drm.mode.hdisplay, drm.mode.vdisplay);
        return;
    }

    let fonts = match Fonts::load() {
        Ok(f) => f,
        Err(e) => {
            kmsg(&format!("fonts failed: {e}"));
            eprintln!("vela: fonts: {e}");
            std::process::exit(2);
        }
    };
    kmsg("fonts ok");

    let (width, height) = (drm.mode.hdisplay as u32, drm.mode.vdisplay as u32);

    if let Some(out) = value("--frame") {
        let mut app = App::with_device(probe::device_spec());
        app.st.fonts_note = fonts.families().into();
        let dir = value("--package-dir").unwrap_or_else(|| "/data/vela/in".to_string());
        let (packages, facts) = probe::scan_packages(&dir);
        app.set_package_dir(&dir);
        app.set_super_layout(probe::super_layout());
        app.load_packages(packages, facts);
        if let Some((name, path)) = probe::find_dsu_candidate(&dir) {
            app.set_dsu_candidate(&name, path);
        }
        app.apply_runtime(&probe::runtime());
        match value("--page").as_deref() {
            Some("home") => app.goto("home"),
            Some("install") => app.goto("install"),
            Some("plan") => app.goto("plan"),
            Some("progress") => app.goto("progress"),
            Some("transfer") => app.goto("transfer"),
            Some("boot") => app.goto("boot"),
            Some("storage") => app.goto("storage"),
            Some("tools") => app.goto("tools"),
            Some("triage") => app.goto("triage"),
            Some("timeline") => app.goto("timeline"),
            Some("settings") => app.goto("settings"),
            _ => {}
        }
        // one overlay at a time, so a single frame can prove what a panel looks
        // like without a finger on the glass
        match value("--show").as_deref() {
            Some("power") => {
                app.goto("settings");
                app.activate(&vela_ui::Act::OpenPower);
            }
            Some("usb") => {
                app.goto("tools");
                app.activate(&vela_ui::Act::OpenUsb);
            }
            Some("storage") => {
                app.goto("tools");
                app.activate(&vela_ui::Act::Tool(7));
                // a frame is drawn once, so the scan runs inline instead of
                // waiting for the loop to pick it up
                app.set_storage(vela_host::storage::scan());
            }
            Some("fbe") => {
                app.goto("tools");
                app.activate(&vela_ui::Act::Tool(4));
            }
            _ => {}
        }
        let rgba = render(&app, &fonts, width, height);
        match drm.create_fb(width, height) {
            Ok((fb_id, pitch, size_bytes, ptr)) => {
                blit(ptr, pitch, width, height, &rgba);
                // read the buffer back and save it: proof the pixels really landed
                let mut back = vec![0u8; width as usize * height as usize * 4];
                for y in 0..height as usize {
                    for x in 0..width as usize {
                        unsafe {
                            let p = ptr.add(y * pitch as usize + x * 4);
                            let i = (y * width as usize + x) * 4;
                            back[i] = *p.add(2);
                            back[i + 1] = *p.add(1);
                            back[i + 2] = *p;
                            back[i + 3] = 0xFF;
                        }
                    }
                }
                let Some(size) = vela_ui::canvas::IntSize::from_wh(width, height) else {
                    eprintln!("vela: frame buffer says {width}x{height}, nothing to save");
                    std::process::exit(2);
                };
                let Some(pixmap) = vela_ui::canvas::Pixmap::from_vec(back, size) else {
                    eprintln!("vela: frame buffer pixels do not fit {width}x{height}");
                    std::process::exit(2);
                };
                if let Err(e) = pixmap.save_png(Path::new(&out)) {
                    eprintln!("vela: save {out}: {e}");
                    std::process::exit(2);
                }
                println!(
                    "fb {fb_id} · {width}x{height} · pitch {pitch} · {} MiB → {out}",
                    size_bytes / 1048576
                );
            }
            Err(e) => {
                eprintln!("vela: create fb: {e}");
                std::process::exit(2);
            }
        }
        return;
    }

    // --run: own the panel until --seconds or a second power press
    let lang = match value("--lang").as_deref() {
        Some("en") => Lang::En,
        _ => Lang::Zh,
    };
    // 0 means "no time limit": a recovery UI stays until the user leaves it
    let seconds: u64 = value("--seconds")
        .and_then(|s| s.parse().ok())
        .unwrap_or(30);

    // 开机第一件事：把 /data 解开。它跟面板无关，所以放在取面板之前——面板被
    // 别的 DRM master 占着时，这一台机器照样应该有 /data 可读。
    let unlock = vela_host::fbe::open_data(vela_host::fbe::Stage::Map);
    match &unlock {
        Ok(report) => kmsg(&format!("fbe: {}", report.lines().join(" · "))),
        Err(why) => kmsg(&format!("fbe: {}", why.zh())),
    }

    backlight_up();
    let (fb_id, pitch, _size, ptr) = match drm.create_fb(width, height) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("vela: create fb: {e}");
            std::process::exit(2);
        }
    };
    let Some(saved) = drm.save_crtc() else {
        eprintln!("vela: cannot read the current CRTC state; refusing to take the panel");
        std::process::exit(3);
    };
    let mut guard = CrtcGuard::new(&drm, saved);
    guard.arm();
    if let Err(e) = drm.set_master() {
        guard.restore();
        eprintln!("vela: set master: {e} (stop surfaceflinger first)");
        std::process::exit(3);
    }
    if let Err(e) = drm.set_crtc(fb_id, &drm.mode) {
        drm.drop_master();
        guard.restore();
        eprintln!("vela: setcrtc: {e} (another DRM master is holding the panel)");
        std::process::exit(3);
    }
    if let Some(crtc) = drm.save_crtc() {
        eprintln!(
            "vela: crtc after set fb={} mode_valid={}",
            crtc.fb_id, crtc.mode_valid
        );
    }

    let mut app = App::with_device(probe::device_spec());
    app.st.fonts_note = fonts.families().into();
    app.lang = lang;
    app.goto("home");
    let dir = value("--package-dir").unwrap_or_else(|| "/data/vela/in".to_string());
    let (packages, facts) = probe::scan_packages(&dir);
    app.set_package_dir(&dir);
    app.set_super_layout(probe::super_layout());
    app.load_packages(packages, facts);
    if let Some((name, path)) = probe::find_dsu_candidate(&dir) {
        app.set_dsu_candidate(&name, path);
    }
    match &unlock {
        Ok(report) => {
            app.st.data_mounted = report.mounted;
            app.st.fbe_lines = report.lines();
            app.st.fbe_error = None;
        }
        Err(why) => {
            app.st.data_mounted = false;
            app.st.fbe_lines.clear();
            app.st.fbe_error = Some(why.zh());
        }
    }
    app.apply_runtime(&probe::runtime());
    app.enable_system_commands();
    match value("--page").as_deref() {
        Some("home") => app.goto("home"),
        Some("install") => app.goto("install"),
        Some("plan") => app.goto("plan"),
        Some("progress") => app.goto("progress"),
        Some("transfer") => app.goto("transfer"),
        Some("boot") => app.goto("boot"),
        Some("storage") => app.goto("storage"),
        Some("tools") => app.goto("tools"),
        Some("triage") => app.goto("triage"),
        Some("timeline") => app.goto("timeline"),
        Some("settings") => app.goto("settings"),
        _ => {}
    }
    // --sheet 让文档/截图脚本能打开某个浮层（现在只有 Wi-Fi）
    if let Some(name) = value("--sheet") {
        if name == "wifi" {
            app.activate(&Act::OpenWifi);
        }
    }
    let uinput = if has("--uinput-touch") {
        match UinputTouch::create() {
            Some(touch) => {
                println!("vela: uinput touch ready");
                Some(touch)
            }
            None => {
                eprintln!("vela: uinput touch unavailable");
                None
            }
        }
    } else {
        None
    };
    let mut keys = Keys::open(has("--touch-debug"));
    // 没有 adb 的时候，屏幕是唯一的眼睛：把输入设备数量和触摸轴状态记进内核日志，
    // 这样"点了没反应"能立刻区分成三种原因（没打开 / 没有轴 / 轴读到了但没映射）。
    {
        let total = keys.devs.len();
        let touches = keys.touches();
        let singles = keys.devs.iter().filter(|dev| dev.touch.single).count();
        kmsg(&format!(
            "input: {total} device(s), {touches} touch, {singles} single"
        ));
        // 警告只在真的没有触摸时弹：一个能用的输入设备是正常状态，不该每次都
        // 在屏幕上盖一张"输入设备 5 个"的条子
        if touches == 0 {
            // 一个都点不动的机器上，唯一能带走的信息是"这些节点到底是谁"：
            // 名字与轴范围进内核日志，重启回 Android 之后还能读
            for dev in &keys.devs {
                kmsg(&format!(
                    "input {} name={:?} x={:?} y={:?} enabled={}",
                    dev.path,
                    device_name(dev.fd()),
                    dev.touch.x,
                    dev.touch.y,
                    dev.touch.enabled
                ));
            }
            let note = if total == 0 {
                "输入设备 0 个 · /dev/input 一个都没打开".to_string()
            } else {
                format!("输入设备 {total} 个 · 都没有触摸轴")
            };
            app.notify(note.clone(), note, Level::Warn);
        }
        if has("--touch-debug") {
            let note = format!("输入设备 {total} 个 · 触摸 {touches} 个（单点 {singles}）");
            app.notify(note.clone(), note, Level::Ok);
        }
    }
    if let Some(mut touch) = uinput {
        // tap the Install tab after the first frames; exercises evdev + App::tap
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            touch.send_tap(330, 3000);
            std::thread::sleep(Duration::from_millis(300));
        });
    }
    println!(
        "vela: {width}x{height} · keys on {} device(s) · {seconds}s",
        keys.devs.len()
    );

    let start = Instant::now();
    let mut last_probe = Instant::now();
    let mut last_tick = Instant::now();
    let mut frame = 0u32;
    let mut last_input_scan = Instant::now();
    let save_run = value("--save-run-frame");
    let save_at: u32 = value("--save-frame-at")
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let mut wifi_poll = 120u32;
    // power key arrives as Enter: one press belongs to the UI, two in a row quit
    let mut power_streak = 0u32;
    let mut last_power: Option<Instant> = None;
    let mut quit_reboot = false;
    loop {
        let tick_now = Instant::now();
        let tick_ms = tick_now.duration_since(last_tick).as_secs_f32() * 1000.0;
        last_tick = tick_now;
        app.tick(tick_ms.min(100.0));

        if app.apply_running() {
            if let Some((written, total)) = probe::apply_progress() {
                app.set_apply_progress(written, total);
            }
            if let Some(code) = probe::apply_status() {
                app.finish_apply(code == 0);
                if code == 0 {
                    app.notify(
                        "物理分区写入完成 · 原块已备份".to_string(),
                        "physical partition written · original blocks backed up".to_string(),
                        Level::Ok,
                    );
                } else {
                    app.notify(
                        format!(
                            "写入失败 · 已回滚，详见 {}/apply.log",
                            probe::logs_dir().display()
                        ),
                        format!(
                            "write failed · rolled back, see {}/apply.log",
                            probe::logs_dir().display()
                        ),
                        Level::Err,
                    );
                }
            }
        }
        if app.dsu_installing() {
            if let Some(code) = probe::dsu_install_code() {
                if code != 0 {
                    app.clear_dsu_installing();
                    app.notify(
                        format!(
                            "DSU 安装失败（退出码 {code}）· 看 {}/dsu-install.log",
                            probe::logs_dir().display()
                        ),
                        format!(
                            "DSU install failed (exit {code}) · see {}/dsu-install.log",
                            probe::logs_dir().display()
                        ),
                        Level::Err,
                    );
                }
            }
        }
        if let Some(path) = app.take_list_dir() {
            match probe::list_dir(&path) {
                Ok((path, entries)) => app.set_files(path, entries),
                Err(e) => app.set_files_error(e),
            }
        }
        if let Some(command) = app.take_term_cmd() {
            if let Err(e) = probe::spawn_shell(&command) {
                app.set_term_error(e);
            }
        }
        if let Some(result) = probe::poll_shell() {
            match result {
                Ok(lines) => app.set_term_output(lines),
                Err(e) => app.set_term_error(e),
            }
        }
        if app.take_fsck_scan() {
            app.set_fsck_targets(probe::fsck_targets());
        }
        if let Some(cmd) = app.take_fsck_cmd() {
            if let Err(e) = probe::spawn_fsck(&cmd.device, &cmd.fs, cmd.repair) {
                app.set_fsck_error(e);
            }
        }
        if let Some(result) = probe::poll_fsck() {
            match result {
                Ok((code, lines)) => app.set_fsck_output(code, lines),
                Err(e) => app.set_fsck_error(e),
            }
        }
        if let Some(export) = app.take_export() {
            match probe::save_report(&export.stem, &export.text) {
                Ok((path, bytes)) => {
                    kmsg(&format!("export: {path} ({bytes} bytes)"));
                    app.set_export_saved(path, bytes)
                }
                Err(why) => {
                    kmsg(&format!("export failed: {why}"));
                    app.set_export_failed(why)
                }
            }
        }
        if app.take_storage_scan() {
            app.set_storage(vela_host::storage::scan());
        }
        if app.take_backup_scan() {
            app.set_backup_scan(probe::backup_parts(), probe::backup_files());
        }
        if let Some(cmd) = app.take_backup_cmd() {
            let started = if cmd.restore {
                probe::spawn_restore(&cmd.part, &cmd.path)
            } else {
                probe::spawn_backup(&cmd.part, &cmd.device)
            };
            if let Err(e) = started {
                app.set_backup_error(e);
            }
        }
        if app.backup_running() {
            if let Some((written, total)) = probe::backup_progress() {
                app.set_backup_progress(written, total);
            }
        }
        if let Some(result) = probe::poll_backup() {
            match result {
                Ok(lines) => app.set_backup_done(lines),
                Err(e) => app.set_backup_error(e),
            }
        }
        if app.take_usb_scan() {
            let info = probe::usb_info();
            app.set_usb_scan(info.modes, info.state, info.adb_service);
        }
        if let Some(mode) = app.take_usb_cmd() {
            if let Err(e) = probe::spawn_usb(&mode) {
                app.set_usb_error(e);
            }
        }
        if let Some(result) = probe::poll_usb() {
            match result {
                Ok(lines) => app.set_usb_done(lines),
                Err(e) => app.set_usb_error(e),
            }
        }
        if app.take_rollback_scan() {
            app.set_rollback_pool(probe::rollback_pool());
        }
        if let Some(cmd) = app.take_rollback_cmd() {
            if let Err(e) =
                probe::spawn_rollback(&cmd.disk, cmd.offset, cmd.len, &cmd.path, &cmd.sha256)
            {
                app.set_rollback_error(e);
            }
        }
        if let Some(result) = probe::poll_rollback() {
            match result {
                Ok(lines) => app.set_rollback_done(lines),
                Err(e) => app.set_rollback_error(e),
            }
        }
        probe::dsu_ledger_poll();
        if app.take_ledger_scan() {
            app.set_ledger(probe::ledger());
        }
        if app.take_recipes_scan() {
            app.set_recipes(probe::recipes());
        }
        // Wi-Fi: commands go out to a worker thread, answers come back once
        if let Some(cmd) = app.take_wifi_cmd() {
            if let Err(e) = probe::wifi_start(cmd) {
                app.set_wifi_error(&e);
            }
        }
        if let Some(outcome) = probe::wifi_take() {
            match outcome {
                probe::WifiOutcome::Scanned(rows) => {
                    let networks = rows
                        .into_iter()
                        .map(|row| {
                            let bars = row.bars();
                            let secured = row.secured();
                            vela_core::WifiNetwork {
                                ssid: row.ssid,
                                signal: row.signal,
                                bars,
                                secured,
                            }
                        })
                        .collect();
                    app.set_wifi_networks(networks);
                }
                probe::WifiOutcome::Joined { ssid, ip } => app.set_wifi_joined(&ssid, &ip),
                probe::WifiOutcome::Forgotten(ssid) => {
                    app.notify(
                        format!("已忘记 {ssid} · 重新扫描"),
                        format!("forgot {ssid} · scanning again"),
                        Level::Info,
                    );
                    let _ = probe::wifi_start(vela_app::WifiCmd::Scan);
                }
                probe::WifiOutcome::Failed(message) => app.set_wifi_error(&message),
            }
            wifi_poll = 0;
        }
        // the radio itself is read a couple of times a second, not every frame
        wifi_poll += 1;
        if wifi_poll >= 120 {
            wifi_poll = 0;
            let state = probe::wifi_probe();
            app.set_wifi_probe(
                state.available,
                &state.reason,
                state.enabled,
                state.connected,
                &state.ssid,
                &state.ip,
                state.signal,
            );
        }
        // the download queue is files on disk: commands go out, state comes back
        if let Some(cmd) = app.take_fetch_cmd() {
            if let Err(e) = probe::fetch_command(cmd) {
                app.notify(
                    format!("下载队列：{e}"),
                    format!("download queue: {e}"),
                    Level::Err,
                );
            }
            app.request_fetch_scan();
        }
        if app.take_fetch_scan() {
            app.set_fetches(probe::fetch_queue());
        }
        if let Some((index, have, total)) = probe::fetch_progress() {
            app.set_fetch_progress(index, have, total);
        }
        if let Some((index, code, message, verified)) = probe::fetch_status() {
            let state = match code {
                0 => vela_core::FetchState::Done,
                2 => vela_core::FetchState::Paused,
                _ => vela_core::FetchState::Failed,
            };
            app.set_fetch_status(index, state, &message, verified);
            app.request_fetch_scan();
        }
        if app.take_kernel_log_scan() {
            app.set_kernel_log(probe::kernel_log());
        }
        if app.take_package_scan() {
            // a download that landed is a package like any other
            let (packages, facts) = probe::scan_packages(&dir);
            app.load_packages(packages, facts);
            if let Some((name, path)) = probe::find_dsu_candidate(&dir) {
                app.set_dsu_candidate(&name, path);
            }
        }
        if last_probe.elapsed() >= Duration::from_secs(2) {
            let mut rt = if app.dsu_installing() {
                probe::runtime()
            } else {
                probe::runtime_quick()
            };
            // `st.slot` is the boot page's next-boot choice; the probe reports
            // the slot we are running from, so it must not overwrite a switch.
            rt.slot = None;
            app.apply_runtime(&rt);
            last_probe = Instant::now();
        }
        let rgba = render(&app, &fonts, width, height);
        blit(ptr, pitch, width, height, &rgba);
        unsafe {
            libc::msync(
                ptr as *mut c_void,
                (pitch as usize).saturating_mul(height as usize),
                libc::MS_SYNC,
            );
        }
        drm.dirty_fb(fb_id);
        frame += 1;
        if frame.is_multiple_of(120) {
            backlight_up();
        }
        if frame == save_at {
            if let Some(out) = save_run.as_deref() {
                save_fb(ptr, pitch, width, height, out);
                eprintln!("vela: saved run frame {out}");
            }
        }

        // 由 init 拉起时可能比 /dev/input 早：摸着没有触摸轴就每秒补扫一次，
        // 一旦补上了就在界面上说一声，省得"点了没反应"要重刷镜像才能查。
        if keys.touches() == 0 && last_input_scan.elapsed() >= Duration::from_secs(1) {
            last_input_scan = Instant::now();
            let before = keys.devs.len();
            keys.rescan(has("--touch-debug"));
            // every attempt is worth a line: after `stop recovery` there is no
            // adb, and this file is the only thing the next boot can read
            kmsg(&format!(
                "input: rescan #{} {} -> {} device(s), {} touch",
                keys.scans,
                before,
                keys.devs.len(),
                keys.touches()
            ));
        }

        let pressed = keys.poll(Duration::from_millis(120));
        let mut quit = false;
        for event in pressed {
            match event {
                InputEvent::Key(k) => {
                    app.key(k);
                    if matches!(k, Key::Enter) && frame > 3 {
                        // 电源键在这里被当成 Enter：按一下只交给界面，
                        // 连按两下（700ms 内）才退出 App，和 --seconds 之前的注释一致。
                        let now = Instant::now();
                        let recent = last_power
                            .map(|t| now.duration_since(t) <= Duration::from_millis(700))
                            .unwrap_or(false);
                        power_streak = if recent { power_streak + 1 } else { 1 };
                        last_power = Some(now);
                        if power_streak >= 2 {
                            quit = true;
                            quit_reboot = true;
                        }
                    } else {
                        power_streak = 0;
                    }
                }
                InputEvent::Tap(x, y) => {
                    if has("--touch-debug") {
                        // Which page and which panel the tap landed in: a tap
                        // that opens the wrong panel is otherwise invisible.
                        eprintln!(
                            "vela: touch tap {x:.1},{y:.1} · page={:?} · backup={} fbe={} fsck={} storage={}",
                            app.page,
                            app.st.show_backup,
                            app.st.show_fbe,
                            app.st.show_fsck,
                            app.st.show_storage
                        );
                        let note = format!("tap {x:.0},{y:.0}");
                        app.notify(note.clone(), note, Level::Info);
                    }
                    app.tap(x, y);
                }
            }
        }
        if let Some(cmd) = app.take_system_cmd() {
            let (zh, en) = match &cmd {
                SystemCmd::DsuEnableOnce => (
                    "已启用单次启动 · 手动重启后进入 DSU",
                    "single-boot enabled · reboot to enter DSU",
                ),
                SystemCmd::DsuBootOnce => (
                    "已启用单次启动 · 正在重启",
                    "single-boot enabled · rebooting",
                ),
                SystemCmd::DsuDisable => (
                    "已停用 · 手动重启后回原厂",
                    "disabled · reboot back to stock",
                ),
                SystemCmd::DsuWipe => (
                    "DSU 访客已擦除 · 原厂数据未动",
                    "DSU guest wiped · stock data untouched",
                ),
                SystemCmd::DsuInstall(_) => (
                    "DSU 后台安装已开始 · 日志在 /data/vela/logs",
                    "background DSU install started · log in /data/vela/logs",
                ),
                SystemCmd::ApplyPackage(_) => (
                    "写入完成 · 原块已备份到 /data/vela/backup",
                    "write finished · original blocks backed up in /data/vela/backup",
                ),
                SystemCmd::ApplyRecipe(_) => (
                    "配方已在后台开始 · 原块备份到 /data/vela/backup",
                    "recipe started in the background · original blocks go to /data/vela/backup",
                ),
                SystemCmd::SetTimezone(_) => {
                    ("时区已保存到 /metadata", "time zone saved in /metadata")
                }
                SystemCmd::Reboot => ("正在重启设备…", "rebooting the device…"),
                SystemCmd::PowerTo(target) => match *target {
                    "bootloader" => ("正在重启到 bootloader…", "rebooting to the bootloader…"),
                    "recovery" => ("正在重启到 recovery…", "rebooting to recovery…"),
                    "off" => ("正在关机…", "powering off…"),
                    _ => ("正在重启设备…", "rebooting the device…"),
                },
                SystemCmd::BootStock => (
                    "已停用 DSU · 正在重启回原厂",
                    "DSU disabled · rebooting to stock",
                ),
            };
            let is_install = matches!(&cmd, SystemCmd::DsuInstall(_));
            let is_apply = matches!(&cmd, SystemCmd::ApplyPackage(_));
            match probe::execute(cmd) {
                Ok(()) => app.notify(zh.to_string(), en.to_string(), Level::Ok),
                Err(e) => {
                    if is_install {
                        app.clear_dsu_installing();
                    }
                    if is_apply {
                        app.finish_apply(false);
                    }
                    app.notify(
                        format!("命令失败：{e}"),
                        format!("command failed: {e}"),
                        Level::Err,
                    );
                }
            }
            app.apply_runtime(&probe::runtime());
        }
        if quit || (seconds > 0 && start.elapsed() > Duration::from_secs(seconds)) {
            break;
        }
    }

    guard.restore();
    drm.drop_master();
    println!("vela: {frame} frame(s) · panel handed back");

    // A deliberate exit (double power press) must not leave a black panel
    // behind: this ramdisk stopped the recovery UI before starting Vela, so
    // nothing else would paint. Reboot instead of returning to a dead screen.
    if quit_reboot {
        println!("vela: 用户退出 · 重启设备");
        let _ = probe::execute(SystemCmd::Reboot);
    }
}
