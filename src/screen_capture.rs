//! Cross-platform screen capture for video calls.
//!
//! Captures a display on Windows (GDI `BitBlt` across `EnumDisplayMonitors`),
//! macOS (`CoreGraphics`), or Linux (`ffmpeg` `x11grab` when available),
//! converting and scaling each frame directly into tightly packed YUV 4:2:0
//! within the call's video budget.

use std::time::{Duration, Instant};

use crate::camera::{Read, fit_even};

/// Default capture rate for screen sharing: legible motion without overloading
/// the encoder or desktop compositor.
pub const DEFAULT_FPS: u32 = 15;

/// Whether a screen-share target captures an entire monitor or a single window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Display,
    Window,
}

/// Downscaled RGBA8 snapshot of a screen or window for the picker grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub width: usize,
    pub height: usize,
    /// Tightly packed RGBA8 pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

/// One shareable screen or open application window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub label: String,
    pub kind: TargetKind,
    pub preview: Option<Preview>,
}

fn normalize_targets(mut found: Vec<Target>) -> Vec<Target> {
    for target in &mut found {
        let trimmed = target.label.trim();
        if trimmed.is_empty() {
            target.label = match target.kind {
                TargetKind::Display => "Display".to_owned(),
                TargetKind::Window => "Window".to_owned(),
            };
        } else if trimmed != target.label {
            target.label = trimmed.to_owned();
        }
    }
    found
}

/// Displays and windows this machine offers for screen sharing (fast listing without snapshots).
pub fn targets() -> Vec<Target> {
    normalize_targets(backend::targets())
}

/// Displays and windows with downscaled thumbnail snapshots captured for the visual picker.
pub fn targets_with_previews() -> Vec<Target> {
    normalize_targets(backend::targets_with_previews())
}

/// Displays and windows this machine offers, as `(id, label)`.
pub fn screens() -> Vec<(String, String)> {
    targets()
        .into_iter()
        .map(|target| (target.id, target.label))
        .collect()
}

/// One open screen capture source, delivering YUV 4:2:0 frames of [`Source::size`].
pub struct Source {
    screen: backend::Screen,
    size: (usize, usize),
    fps: u32,
    next_frame: Option<Instant>,
}

impl Source {
    /// Opens display `id` (or the primary/first display when `None`) scaled to
    /// fit `budget` at `fps`.
    pub fn open(id: Option<&str>, budget: (usize, usize), fps: u32) -> Result<Self, String> {
        let id = match id {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => {
                screens()
                    .into_iter()
                    .next()
                    .ok_or_else(|| "no display is available".to_owned())?
                    .0
            }
        };
        let fps = fps.clamp(5, 20);
        let screen = backend::Screen::open(&id, budget, fps)?;
        let size = fit_even(screen.native_size(), budget);
        log::info!(
            "[CALL] screen capture opened id={id} native={}x{} delivering={}x{} fps={fps}",
            screen.native_size().0,
            screen.native_size().1,
            size.0,
            size.1
        );
        Ok(Self {
            screen,
            size,
            fps,
            next_frame: None,
        })
    }

    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }

    fn pace(&mut self) {
        let interval = Duration::from_secs_f64(1.0 / f64::from(self.fps.max(1)));
        let now = Instant::now();
        if let Some(target) = self.next_frame
            && target > now
        {
            std::thread::sleep(target - now);
            self.next_frame = Some(target + interval);
            return;
        }
        self.next_frame = Some(now + interval);
    }

    /// Captures the next screen frame and writes tightly packed YUV 4:2:0 of
    /// `size` into `out` (Y, then U, then V).
    pub fn read(&mut self, out: &mut [u8], size: (usize, usize)) -> Read {
        self.pace();
        let taken = Instant::now();
        match self.screen.capture(out, size) {
            Ok(true) => Read::Frame(taken),
            Ok(false) => Read::Idle,
            Err(error) => {
                log::warn!("[CALL] screen capture stopped delivering: {error}");
                Read::Ended
            }
        }
    }

    /// Paces to the next frame slot without grabbing pixels.
    pub fn skip(&mut self) -> Read {
        self.pace();
        Read::Frame(Instant::now())
    }

    /// Releases capture resources.
    pub fn stop(&mut self) {
        self.screen.stop();
    }
}

/// Converts and scales an packed BGRA (`is_rgba = false`) or RGBA (`is_rgba = true`)
/// frame directly into tightly packed YUV 4:2:0 `out` using BT.601 studio range.
/// Both `dst_size.0` and `dst_size.1` must be non-zero even integers, and `out`
/// must hold `dst_size.0 * dst_size.1 * 3 / 2` bytes.
pub(crate) fn rgba_bgra_to_i420_scaled(
    src: &[u8],
    src_size: (usize, usize),
    src_stride: usize,
    dst_size: (usize, usize),
    out: &mut [u8],
    is_rgba: bool,
) -> bool {
    let (src_w, src_h) = src_size;
    let (dst_w, dst_h) = dst_size;
    if src_w == 0
        || src_h == 0
        || dst_w < 2
        || dst_h < 2
        || !dst_w.is_multiple_of(2)
        || !dst_h.is_multiple_of(2)
        || src_stride < src_w * 4
    {
        return false;
    }
    let y_len = dst_w * dst_h;
    let uv_len = (dst_w / 2) * (dst_h / 2);
    let needed = y_len + uv_len * 2;
    if out.len() < needed {
        return false;
    }
    let Some(last_row_end) = (src_h - 1)
        .checked_mul(src_stride)
        .and_then(|offset| offset.checked_add(src_w * 4))
    else {
        return false;
    };
    if src.len() < last_row_end {
        return false;
    }

    let (y_out, rest) = out[..needed].split_at_mut(y_len);
    let (u_out, v_out) = rest.split_at_mut(uv_len);

    let cols: Vec<usize> = (0..dst_w).map(|c| c * src_w / dst_w).collect();
    let chroma_w = dst_w / 2;

    for row in 0..dst_h {
        let sy = row * src_h / dst_h;
        let row_bytes = &src[sy * src_stride..sy * src_stride + src_w * 4];
        let y_row = &mut y_out[row * dst_w..(row + 1) * dst_w];
        let even_row = row.is_multiple_of(2);
        let uv_row_base = (row / 2) * chroma_w;

        for (col, &sx) in cols.iter().enumerate() {
            let px = sx * 4;
            let (r, g, b) = if is_rgba {
                (
                    i32::from(row_bytes[px]),
                    i32::from(row_bytes[px + 1]),
                    i32::from(row_bytes[px + 2]),
                )
            } else {
                (
                    i32::from(row_bytes[px + 2]),
                    i32::from(row_bytes[px + 1]),
                    i32::from(row_bytes[px]),
                )
            };
            let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_row[col] = y.clamp(0, 255) as u8;

            if even_row && col.is_multiple_of(2) {
                let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                let uv_idx = uv_row_base + (col / 2);
                u_out[uv_idx] = u.clamp(0, 255) as u8;
                v_out[uv_idx] = v.clamp(0, 255) as u8;
            }
        }
    }

    true
}

/// Downscales a packed BGRA (`is_rgba = false`) or RGBA (`is_rgba = true`) image into an
/// aspect-preserving RGBA8 [`Preview`] fitting within `max_size`.
pub(crate) fn bgra_to_rgba_thumbnail(
    src: &[u8],
    src_size: (usize, usize),
    src_stride: usize,
    max_size: (usize, usize),
    is_rgba: bool,
) -> Option<Preview> {
    let (src_w, src_h) = src_size;
    let (max_w, max_h) = max_size;
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 || src_stride < src_w * 4 {
        return None;
    }
    let last_row_end = (src_h - 1)
        .checked_mul(src_stride)?
        .checked_add(src_w * 4)?;
    if src.len() < last_row_end {
        return None;
    }
    let scale = (max_w as f64 / src_w as f64)
        .min(max_h as f64 / src_h as f64)
        .min(1.0);
    let dst_w = ((src_w as f64 * scale).round() as usize).max(1);
    let dst_h = ((src_h as f64 * scale).round() as usize).max(1);

    let mut rgba = Vec::with_capacity(dst_w * dst_h * 4);
    let cols: Vec<usize> = (0..dst_w).map(|c| c * src_w / dst_w).collect();
    for row in 0..dst_h {
        let sy = row * src_h / dst_h;
        let row_bytes = &src[sy * src_stride..sy * src_stride + src_w * 4];
        for &sx in &cols {
            let px = sx * 4;
            if is_rgba {
                rgba.extend_from_slice(&[row_bytes[px], row_bytes[px + 1], row_bytes[px + 2], 255]);
            } else {
                rgba.extend_from_slice(&[row_bytes[px + 2], row_bytes[px + 1], row_bytes[px], 255]);
            }
        }
    }
    Some(Preview {
        width: dst_w,
        height: dst_h,
        rgba,
    })
}

#[cfg(target_os = "windows")]
mod backend {
    use super::{Preview, Target, TargetKind, bgra_to_rgba_thumbnail};
    use windows::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
        GetDIBits, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, ROP_CODE,
        ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, WS_EX_TOOLWINDOW,
    };
    use windows_core::BOOL;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn PrintWindow(hwnd: HWND, hdc_blt: HDC, flags: u32) -> BOOL;
    }

    const MONITORINFOF_PRIMARY: u32 = 1;
    const PW_RENDERFULLCONTENT: u32 = 2;
    const WINDOW_PREFIX: &str = "win:";
    const THUMB_MAX: (usize, usize) = (240, 135);
    const MAX_WINDOW_PREVIEWS: usize = 18;

    #[derive(Clone)]
    struct MonitorDesc {
        id: String,
        label: String,
        rect: RECT,
        primary: bool,
    }

    #[derive(Clone)]
    struct WindowDesc {
        id: String,
        label: String,
        hwnd: HWND,
        rect: RECT,
    }

    unsafe extern "system" fn enum_monitor_cb(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<MonitorDesc>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) }.as_bool() {
            let rect = info.monitorInfo.rcMonitor;
            let width = (rect.right - rect.left).max(1);
            let height = (rect.bottom - rect.top).max(1);
            let primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
            let end = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device_name = String::from_utf16_lossy(&info.szDevice[..end]);
            let index = list.len() + 1;
            let id = if device_name.trim().is_empty() {
                format!("display:{index}")
            } else {
                device_name
            };
            let label = if primary {
                format!("Display {index} ({width}×{height}, Primary)")
            } else {
                format!("Display {index} ({width}×{height})")
            };
            list.push(MonitorDesc {
                id,
                label,
                rect,
                primary,
            });
        }
        BOOL(1)
    }

    fn enumerate_monitors() -> Vec<MonitorDesc> {
        let mut list: Vec<MonitorDesc> = Vec::new();
        let lparam = LPARAM((&raw mut list) as isize);
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(enum_monitor_cb), lparam);
        }
        // Put the primary monitor first so "Primary display" selects it reliably.
        list.sort_by_key(|m| !m.primary);
        list
    }

    unsafe extern "system" fn enum_window_cb(hwnd: HWND, data: LPARAM) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<WindowDesc>) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE);
            if (ex_style & WS_EX_TOOLWINDOW.0 as i32) != 0 {
                return BOOL(1);
            }
            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
            {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let copied = GetWindowTextW(hwnd, &mut buf);
            if copied <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&buf[..copied as usize]);
            let title = title.trim();
            if title.is_empty() || title == "Program Manager" {
                return BOOL(1);
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }
            if (rect.right - rect.left) < 64 || (rect.bottom - rect.top) < 64 {
                return BOOL(1);
            }
            list.push(WindowDesc {
                id: format!("{WINDOW_PREFIX}{}", hwnd.0 as usize),
                label: title.to_owned(),
                hwnd,
                rect,
            });
        }
        BOOL(1)
    }

    fn enumerate_windows() -> Vec<WindowDesc> {
        let mut list: Vec<WindowDesc> = Vec::new();
        let lparam = LPARAM((&raw mut list) as isize);
        unsafe {
            let _ = EnumWindows(Some(enum_window_cb), lparam);
        }
        list
    }

    pub fn targets() -> Vec<Target> {
        let mut out: Vec<Target> = enumerate_monitors()
            .into_iter()
            .map(|m| Target {
                id: m.id,
                label: m.label,
                kind: TargetKind::Display,
                preview: None,
            })
            .collect();
        out.extend(enumerate_windows().into_iter().map(|w| Target {
            id: w.id,
            label: w.label,
            kind: TargetKind::Window,
            preview: None,
        }));
        out
    }

    fn capture_thumb(
        screen_dc: HDC,
        mem_dc: HDC,
        width: i32,
        height: i32,
        draw: impl FnOnce(HDC) -> bool,
    ) -> Option<Preview> {
        if width < 2 || height < 2 {
            return None;
        }
        unsafe {
            let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
            if bitmap.is_invalid() {
                return None;
            }
            let old_obj = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
            let ok = draw(mem_dc);
            let preview = if ok {
                let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let copied = GetDIBits(
                    mem_dc,
                    bitmap,
                    0,
                    height as u32,
                    Some(buf.as_mut_ptr().cast()),
                    &raw mut bmi,
                    DIB_RGB_COLORS,
                );
                if copied != 0 {
                    let (w, h) = (width as usize, height as usize);
                    bgra_to_rgba_thumbnail(&buf, (w, h), w * 4, THUMB_MAX, false)
                } else {
                    None
                }
            } else {
                None
            };
            if !old_obj.is_invalid() {
                let _ = SelectObject(mem_dc, old_obj);
            }
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            preview
        }
    }

    pub fn targets_with_previews() -> Vec<Target> {
        let monitors = enumerate_monitors();
        let windows = enumerate_windows();
        let screen_dc = unsafe { GetDC(None) };
        let mem_dc = if screen_dc.is_invalid() {
            HDC::default()
        } else {
            unsafe { CreateCompatibleDC(Some(screen_dc)) }
        };
        let can_capture = !screen_dc.is_invalid() && !mem_dc.is_invalid();

        let mut out = Vec::with_capacity(monitors.len() + windows.len());
        for m in monitors {
            let w = m.rect.right - m.rect.left;
            let h = m.rect.bottom - m.rect.top;
            let preview = if can_capture {
                capture_thumb(screen_dc, mem_dc, w, h, |dc| unsafe {
                    BitBlt(
                        dc,
                        0,
                        0,
                        w,
                        h,
                        Some(screen_dc),
                        m.rect.left,
                        m.rect.top,
                        ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
                    )
                    .is_ok()
                })
            } else {
                None
            };
            out.push(Target {
                id: m.id,
                label: m.label,
                kind: TargetKind::Display,
                preview,
            });
        }

        for (idx, win) in windows.into_iter().enumerate() {
            let w = win.rect.right - win.rect.left;
            let h = win.rect.bottom - win.rect.top;
            let preview = if can_capture && idx < MAX_WINDOW_PREVIEWS {
                capture_thumb(screen_dc, mem_dc, w, h, |dc| unsafe {
                    if PrintWindow(win.hwnd, dc, PW_RENDERFULLCONTENT).as_bool() {
                        true
                    } else {
                        BitBlt(
                            dc,
                            0,
                            0,
                            w,
                            h,
                            Some(screen_dc),
                            win.rect.left,
                            win.rect.top,
                            ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
                        )
                        .is_ok()
                    }
                })
            } else {
                None
            };
            out.push(Target {
                id: win.id,
                label: win.label,
                kind: TargetKind::Window,
                preview,
            });
        }

        unsafe {
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            if !screen_dc.is_invalid() {
                ReleaseDC(None, screen_dc);
            }
        }
        out
    }

    enum CaptureMode {
        Monitor { left: i32, top: i32 },
        Window(HWND),
    }

    pub struct Screen {
        mode: CaptureMode,
        width: i32,
        height: i32,
        screen_dc: HDC,
        mem_dc: HDC,
        bitmap: HBITMAP,
        old_obj: HGDIOBJ,
        buf: Vec<u8>,
    }

    impl Screen {
        pub fn open(id: &str, _budget: (usize, usize), _fps: u32) -> Result<Self, String> {
            let (mode, width, height) = if let Some(raw) = id.strip_prefix(WINDOW_PREFIX) {
                let ptr_val = raw
                    .parse::<usize>()
                    .map_err(|_| "invalid window selection".to_owned())?;
                let hwnd = HWND(ptr_val as *mut std::ffi::c_void);
                if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                    return Err("the selected window is no longer open".to_owned());
                }
                let mut rect = RECT::default();
                unsafe { GetWindowRect(hwnd, &mut rect) }
                    .map_err(|_| "could not read window bounds".to_owned())?;
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                if width < 2 || height < 2 {
                    return Err("the selected window has empty bounds".to_owned());
                }
                (CaptureMode::Window(hwnd), width, height)
            } else {
                let monitors = enumerate_monitors();
                let chosen = monitors
                    .iter()
                    .find(|m| m.id == id)
                    .or_else(|| monitors.first())
                    .ok_or_else(|| "no display is available".to_owned())?;

                let left = chosen.rect.left;
                let top = chosen.rect.top;
                let width = chosen.rect.right - chosen.rect.left;
                let height = chosen.rect.bottom - chosen.rect.top;
                if width <= 0 || height <= 0 {
                    return Err("selected display has empty bounds".to_owned());
                }
                (CaptureMode::Monitor { left, top }, width, height)
            };

            unsafe {
                let screen_dc = GetDC(None);
                if screen_dc.is_invalid() {
                    return Err("could not open screen device context".to_owned());
                }
                let mem_dc = CreateCompatibleDC(Some(screen_dc));
                if mem_dc.is_invalid() {
                    ReleaseDC(None, screen_dc);
                    return Err("could not create compatible display DC".to_owned());
                }
                let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
                if bitmap.is_invalid() {
                    let _ = DeleteDC(mem_dc);
                    ReleaseDC(None, screen_dc);
                    return Err("could not allocate display capture bitmap".to_owned());
                }
                let old_obj = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
                let buf = vec![0u8; (width as usize) * (height as usize) * 4];
                Ok(Self {
                    mode,
                    width,
                    height,
                    screen_dc,
                    mem_dc,
                    bitmap,
                    old_obj,
                    buf,
                })
            }
        }

        pub fn native_size(&self) -> (usize, usize) {
            (self.width as usize, self.height as usize)
        }

        fn ensure_bitmap_size(&mut self, width: i32, height: i32) -> bool {
            if width == self.width && height == self.height {
                return true;
            }
            if width < 2 || height < 2 {
                return false;
            }
            unsafe {
                let fresh = CreateCompatibleBitmap(self.screen_dc, width, height);
                if fresh.is_invalid() {
                    return false;
                }
                let prev = SelectObject(self.mem_dc, HGDIOBJ(fresh.0));
                if !prev.is_invalid() && prev != self.old_obj {
                    let _ = DeleteObject(prev);
                }
                self.bitmap = fresh;
                self.width = width;
                self.height = height;
                self.buf.resize((width as usize) * (height as usize) * 4, 0);
                true
            }
        }

        pub fn capture(
            &mut self,
            out: &mut [u8],
            dst_size: (usize, usize),
        ) -> Result<bool, String> {
            unsafe {
                match self.mode {
                    CaptureMode::Window(hwnd) => {
                        if !IsWindow(Some(hwnd)).as_bool() {
                            return Err("the shared window was closed".to_owned());
                        }
                        if IsIconic(hwnd).as_bool() {
                            return Ok(false);
                        }
                        let mut rect = RECT::default();
                        if GetWindowRect(hwnd, &mut rect).is_err() {
                            return Ok(false);
                        }
                        let width = rect.right - rect.left;
                        let height = rect.bottom - rect.top;
                        if !self.ensure_bitmap_size(width, height) {
                            return Ok(false);
                        }
                        let printed =
                            PrintWindow(hwnd, self.mem_dc, PW_RENDERFULLCONTENT).as_bool();
                        if !printed {
                            let rop = ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0);
                            if BitBlt(
                                self.mem_dc,
                                0,
                                0,
                                self.width,
                                self.height,
                                Some(self.screen_dc),
                                rect.left,
                                rect.top,
                                rop,
                            )
                            .is_err()
                            {
                                return Ok(false);
                            }
                        }
                    }
                    CaptureMode::Monitor { left, top } => {
                        let rop = ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0);
                        if BitBlt(
                            self.mem_dc,
                            0,
                            0,
                            self.width,
                            self.height,
                            Some(self.screen_dc),
                            left,
                            top,
                            rop,
                        )
                        .is_err()
                        {
                            return Ok(false);
                        }
                    }
                }

                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: self.width,
                        biHeight: -self.height, // top-down DIB
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let copied = GetDIBits(
                    self.mem_dc,
                    self.bitmap,
                    0,
                    self.height as u32,
                    Some(self.buf.as_mut_ptr().cast()),
                    &raw mut bmi,
                    DIB_RGB_COLORS,
                );
                if copied == 0 {
                    return Ok(false);
                }
            }
            let (w, h) = self.native_size();
            Ok(super::rgba_bgra_to_i420_scaled(
                &self.buf,
                (w, h),
                w * 4,
                dst_size,
                out,
                false,
            ))
        }

        pub fn stop(&mut self) {}
    }

    impl Drop for Screen {
        fn drop(&mut self) {
            unsafe {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                }
                if !self.mem_dc.is_invalid() {
                    let _ = DeleteDC(self.mem_dc);
                }
                if !self.screen_dc.is_invalid() {
                    ReleaseDC(None, self.screen_dc);
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use std::ffi::c_void;

    type CGDirectDisplayID = u32;
    type CGError = i32;
    type CGImageRef = *mut c_void;
    type CGDataProviderRef = *mut c_void;
    type CFDataRef = *const c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> CGDirectDisplayID;
        fn CGGetActiveDisplayList(
            max_displays: u32,
            active_displays: *mut CGDirectDisplayID,
            display_count: *mut u32,
        ) -> CGError;
        fn CGDisplayPixelsWide(display: CGDirectDisplayID) -> usize;
        fn CGDisplayPixelsHigh(display: CGDirectDisplayID) -> usize;
        fn CGDisplayCreateImage(display: CGDirectDisplayID) -> CGImageRef;
        fn CGImageRelease(image: CGImageRef);
        fn CGImageGetWidth(image: CGImageRef) -> usize;
        fn CGImageGetHeight(image: CGImageRef) -> usize;
        fn CGImageGetBytesPerRow(image: CGImageRef) -> usize;
        fn CGImageGetDataProvider(image: CGImageRef) -> CGDataProviderRef;
        fn CGDataProviderCopyData(provider: CGDataProviderRef) -> CFDataRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFDataGetLength(the_data: CFDataRef) -> isize;
        fn CFRelease(cf: *const c_void);
    }

    fn active_displays() -> Vec<CGDirectDisplayID> {
        let mut count: u32 = 0;
        let err = unsafe { CGGetActiveDisplayList(0, std::ptr::null_mut(), &raw mut count) };
        if err != 0 || count == 0 {
            return Vec::new();
        }
        let mut ids = vec![0u32; count as usize];
        let err = unsafe { CGGetActiveDisplayList(count, ids.as_mut_ptr(), &raw mut count) };
        if err != 0 {
            return Vec::new();
        }
        ids.truncate(count as usize);
        let main = unsafe { CGMainDisplayID() };
        ids.sort_by_key(|&id| id != main);
        ids
    }

    pub fn targets() -> Vec<super::Target> {
        let main = unsafe { CGMainDisplayID() };
        active_displays()
            .into_iter()
            .enumerate()
            .map(|(idx, id)| {
                let w = unsafe { CGDisplayPixelsWide(id) };
                let h = unsafe { CGDisplayPixelsHigh(id) };
                let num = idx + 1;
                let label = if id == main {
                    format!("Display {num} ({w}×{h}, Primary)")
                } else {
                    format!("Display {num} ({w}×{h})")
                };
                super::Target {
                    id: format!("cg:{id}"),
                    label,
                    kind: super::TargetKind::Display,
                    preview: None,
                }
            })
            .collect()
    }

    pub fn targets_with_previews() -> Vec<super::Target> {
        let mut out = targets();
        for target in &mut out {
            let Some(display_id) = target
                .id
                .strip_prefix("cg:")
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            unsafe {
                let image = CGDisplayCreateImage(display_id);
                if image.is_null() {
                    continue;
                }
                let width = CGImageGetWidth(image);
                let height = CGImageGetHeight(image);
                let stride = CGImageGetBytesPerRow(image);
                let provider = CGImageGetDataProvider(image);
                if !provider.is_null() {
                    let cf_data = CGDataProviderCopyData(provider);
                    if !cf_data.is_null() {
                        let ptr = CFDataGetBytePtr(cf_data);
                        let len = CFDataGetLength(cf_data).max(0) as usize;
                        if !ptr.is_null() && len > 0 {
                            let slice = std::slice::from_raw_parts(ptr, len);
                            target.preview = super::bgra_to_rgba_thumbnail(
                                slice,
                                (width, height),
                                stride,
                                (240, 135),
                                false,
                            );
                        }
                        CFRelease(cf_data);
                    }
                }
                CGImageRelease(image);
            }
        }
        out
    }

    pub struct Screen {
        display_id: CGDirectDisplayID,
        native: (usize, usize),
    }

    impl Screen {
        pub fn open(id: &str, _budget: (usize, usize), _fps: u32) -> Result<Self, String> {
            let displays = active_displays();
            let requested = id.strip_prefix("cg:").and_then(|s| s.parse::<u32>().ok());
            let display_id = requested
                .filter(|id| displays.contains(id))
                .or_else(|| displays.first().copied())
                .ok_or_else(|| "no display is available".to_owned())?;
            let w = unsafe { CGDisplayPixelsWide(display_id) }.max(2);
            let h = unsafe { CGDisplayPixelsHigh(display_id) }.max(2);
            Ok(Self {
                display_id,
                native: (w, h),
            })
        }

        pub fn native_size(&self) -> (usize, usize) {
            self.native
        }

        pub fn capture(
            &mut self,
            out: &mut [u8],
            dst_size: (usize, usize),
        ) -> Result<bool, String> {
            unsafe {
                let image = CGDisplayCreateImage(self.display_id);
                if image.is_null() {
                    return Err(
                        "screen capture failed; allow Screen Recording for ZapFast in System Settings"
                            .to_owned(),
                    );
                }
                let width = CGImageGetWidth(image);
                let height = CGImageGetHeight(image);
                let stride = CGImageGetBytesPerRow(image);
                let provider = CGImageGetDataProvider(image);
                if provider.is_null() {
                    CGImageRelease(image);
                    return Ok(false);
                }
                let cf_data = CGDataProviderCopyData(provider);
                if cf_data.is_null() {
                    CGImageRelease(image);
                    return Ok(false);
                }
                let ptr = CFDataGetBytePtr(cf_data);
                let len = CFDataGetLength(cf_data).max(0) as usize;
                let ok = if ptr.is_null() || len == 0 {
                    false
                } else {
                    let slice = std::slice::from_raw_parts(ptr, len);
                    super::rgba_bgra_to_i420_scaled(
                        slice,
                        (width, height),
                        stride,
                        dst_size,
                        out,
                        false,
                    )
                };
                CFRelease(cf_data);
                CGImageRelease(image);
                Ok(ok)
            }
        }

        pub fn stop(&mut self) {}
    }
}

#[cfg(target_os = "linux")]
mod backend {
    use std::io::Read as _;
    use std::process::{Child, ChildStdout, Stdio};

    use crate::camera::{Pixel, fit_even, to_i420};

    pub fn targets() -> Vec<super::Target> {
        if std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) {
            vec![super::Target {
                id: "x11:default".to_owned(),
                label: "Primary display".to_owned(),
                kind: super::TargetKind::Display,
                preview: None,
            }]
        } else {
            Vec::new()
        }
    }

    pub fn targets_with_previews() -> Vec<super::Target> {
        targets()
    }

    pub struct Screen {
        child: Option<Child>,
        stdout: Option<ChildStdout>,
        capture_size: (usize, usize),
        frame_buf: Vec<u8>,
    }

    impl Screen {
        pub fn open(_id: &str, budget: (usize, usize), fps: u32) -> Result<Self, String> {
            let display = std::env::var("DISPLAY")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| {
                    "screen sharing on Linux requires an X11/XWayland DISPLAY".to_owned()
                })?;
            if crate::ffmpeg::resolve().is_none() {
                return Err("FFmpeg is required for screen sharing on Linux".to_owned());
            }
            // Capture at a 16:9 size fitting the video budget cleanly.
            let capture_size = fit_even((1280, 720), budget);
            let frame_len = capture_size.0 * capture_size.1 * 3 / 2;
            let mut cmd = crate::ffmpeg::command();
            cmd.args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "x11grab",
                "-framerate",
                &fps.to_string(),
                "-i",
                &display,
                "-vf",
                &format!(
                    "scale={}:{}:flags=fast_bilinear,format=yuv420p",
                    capture_size.0, capture_size.1
                ),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "yuv420p",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

            let mut child = cmd
                .spawn()
                .map_err(|error| format!("could not start screen capture: {error}"))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "screen capture stdout missing".to_owned())?;
            Ok(Self {
                child: Some(child),
                stdout: Some(stdout),
                capture_size,
                frame_buf: vec![0u8; frame_len],
            })
        }

        pub fn native_size(&self) -> (usize, usize) {
            self.capture_size
        }

        pub fn capture(
            &mut self,
            out: &mut [u8],
            dst_size: (usize, usize),
        ) -> Result<bool, String> {
            let Some(stdout) = self.stdout.as_mut() else {
                return Err("screen capture closed".to_owned());
            };
            stdout
                .read_exact(&mut self.frame_buf)
                .map_err(|error| format!("screen capture ended: {error}"))?;
            let (w, h) = self.capture_size;
            if dst_size == self.capture_size {
                let len = self.frame_buf.len().min(out.len());
                out[..len].copy_from_slice(&self.frame_buf[..len]);
                return Ok(true);
            }
            let Some(picture) = to_i420(Pixel::I420, &self.frame_buf, w, h) else {
                return Ok(false);
            };
            picture.scale_into(dst_size, out);
            Ok(true)
        }

        pub fn stop(&mut self) {
            self.stdout = None;
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    impl Drop for Screen {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod backend {
    pub fn targets() -> Vec<super::Target> {
        Vec::new()
    }

    pub fn targets_with_previews() -> Vec<super::Target> {
        Vec::new()
    }

    pub struct Screen;

    impl Screen {
        pub fn open(_id: &str, _budget: (usize, usize), _fps: u32) -> Result<Self, String> {
            Err("screen sharing is not supported on this platform".to_owned())
        }

        pub fn native_size(&self) -> (usize, usize) {
            (2, 2)
        }

        pub fn capture(
            &mut self,
            _out: &mut [u8],
            _dst_size: (usize, usize),
        ) -> Result<bool, String> {
            Err("screen sharing is not supported on this platform".to_owned())
        }

        pub fn stop(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_and_rgba_convert_to_exact_and_scaled_i420() {
        // Pure red 4x4 BGRA -> [B=0, G=0, R=255, A=255]
        let mut bgra = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            bgra.extend_from_slice(&[0, 0, 255, 255]);
        }
        let mut out = vec![0u8; 4 * 4 * 3 / 2];
        assert!(rgba_bgra_to_i420_scaled(
            &bgra,
            (4, 4),
            16,
            (4, 4),
            &mut out,
            false
        ));
        // BT.601 studio red: Y = 81, U = 90, V = 240
        assert!(out[..16].iter().all(|&y| (y as i32 - 81).abs() <= 1));
        assert!(out[16..20].iter().all(|&u| (u as i32 - 90).abs() <= 1));
        assert!(out[20..24].iter().all(|&v| (v as i32 - 240).abs() <= 1));

        // Pure green 4x4 RGBA downscaled to 2x2: Y = 145, U = 54, V = 34
        let mut rgba = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            rgba.extend_from_slice(&[0, 255, 0, 255]);
        }
        let mut scaled = vec![0u8; 2 * 2 * 3 / 2];
        assert!(rgba_bgra_to_i420_scaled(
            &rgba,
            (4, 4),
            16,
            (2, 2),
            &mut scaled,
            true
        ));
        assert!(scaled[..4].iter().all(|&y| (y as i32 - 145).abs() <= 1));
        assert_eq!(scaled[4], 54);
        assert_eq!(scaled[5], 34);
    }

    #[test]
    fn bgra_thumbnail_swaps_channels_and_preserves_aspect() {
        // 8x4 blue BGRA [255, 0, 0, 128] -> downscale to fit within 4x4 => 4x2 RGBA [0, 0, 255, 255]
        let mut bgra = Vec::with_capacity(8 * 4 * 4);
        for _ in 0..(8 * 4) {
            bgra.extend_from_slice(&[255, 0, 0, 128]);
        }
        let thumb = bgra_to_rgba_thumbnail(&bgra, (8, 4), 8 * 4, (4, 4), false)
            .expect("thumbnail should be created");
        assert_eq!((thumb.width, thumb.height), (4, 2));
        assert_eq!(thumb.rgba.len(), 4 * 2 * 4);
        assert!(thumb.rgba.chunks_exact(4).all(|px| px == [0, 0, 255, 255]));
    }

    #[test]
    fn screens_enumeration_succeeds_without_panicking() {
        let _ = screens();
        let _ = targets();
    }
}
