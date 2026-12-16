//! Native Win32 floating progress pop-out window.
//!
//! Runs as an unowned `WS_POPUP` top-level window on the existing UI thread so
//! `host::run`'s message loop pumps it even while the main window is minimized
//! or hidden. Pixels come from `mdshared_text::Bitmap` (top-down 8-bit BGRA,
//! stride `width * 4`), which matches Win32 GDI's 32-bit top-down `BI_RGB` DIB
//! layout directly.

use super::Action;
use mdshared_text::Bitmap;
use mdshared_ui::{
    corners::{Corners, set_window_corners},
    platform::style_window,
};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
};
use windows::Win32::{
    Foundation::HWND as WinHwnd,
    UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SetLastError, WPARAM,
    },
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, COLORONCOLOR, ClientToScreen,
        DIB_RGB_COLORS, EndPaint, GetDC, GetDeviceCaps, GetMonitorInfoW, HDC, InvalidateRect,
        LOGPIXELSX, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
        MonitorFromPoint, MonitorFromWindow, PAINTSTRUCT, RGBQUAD, ReleaseDC, SRCCOPY,
        ScreenToClient, SetDIBitsToDevice, SetStretchBltMode, StretchDIBits, UpdateWindow,
    },
    UI::WindowsAndMessaging::{
        CS_DROPSHADOW, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyIcon,
        DestroyWindow, GWLP_USERDATA, GetClientRect, GetCursorPos, GetForegroundWindow,
        GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HICON, HTCAPTION, HTCLIENT,
        HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IMAGE_ICON,
        IsWindow, IsWindowVisible, LR_DEFAULTSIZE, LR_SHARED, LoadCursorW, LoadImageW,
        MA_NOACTIVATE, RegisterClassExW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
        SPI_GETWORKAREA, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SWP_SHOWWINDOW, SendMessageW, SetCursor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
        SystemParametersInfoW, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED,
        WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_NCDESTROY,
        WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_PAINT, WM_PRINTCLIENT, WM_SETCURSOR, WM_SETICON,
        WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    },
};

const WIDTH_DIP: f32 = 328.0;
const HEIGHT_DIP: f32 = 154.0;
const HEADER_DIP: f32 = 38.0;
const MARGIN_DIP: f32 = 20.0;

const fn wide_ascii<const N: usize>(s: &[u8]) -> [u16; N] {
    assert!(s.len() + 1 == N);
    let mut out = [0u16; N];
    let mut i = 0;
    while i < s.len() {
        out[i] = s[i] as u16;
        i += 1;
    }
    out
}

const CLASS_NAME: [u16; 24] = wide_ascii(b"InboundFloatingProgress");
const WINDOW_TITLE: [u16; 26] = wide_ascii(b"Inbound Download Progress");
const APP_ICON_RESOURCE_ID: u16 = 1;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> HINSTANCE;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDpiForWindow(hwnd: HWND) -> u32;
    fn GetSystemMetricsForDpi(nindex: i32, dpi: u32) -> i32;
}

struct State {
    hwnd: Cell<HWND>,
    alive: Cell<bool>,
    scale: Cell<f32>,
    dark: Cell<Option<bool>>,
    pinned: Cell<Option<bool>>,
    pressed: Cell<Option<Action>>,
    icon_big: Cell<HICON>,
    icon_small: Cell<HICON>,
    // Only borrowed in brief, non-reentrant leaf scopes (storing a bitmap or
    // blitting pixels inside `WM_PAINT`/`WM_PRINTCLIENT`). Never held across
    // callbacks or reentrant Win32 calls.
    bitmap: RefCell<Option<Bitmap>>,
    notify: Box<dyn Fn(Action)>,
}

impl Drop for State {
    fn drop(&mut self) {
        for icon in [
            self.icon_big.replace(null_mut()),
            self.icon_small.replace(null_mut()),
        ] {
            if !icon.is_null() {
                // SAFETY: `icon` is an owned, unshared handle from `LoadImageW` without
                // `LR_SHARED`. `State::drop` runs only after both `Window::drop` and
                // `WM_NCDESTROY` have released their `Rc<State>`.
                unsafe {
                    DestroyIcon(icon);
                }
            }
        }
    }
}

pub(super) struct Window {
    state: Rc<State>,
}

impl Window {
    pub(super) fn new(notify: impl Fn(Action) + 'static) -> Option<Self> {
        let class = register_class()?;
        let initial_scale = dpi_scale(null_mut());
        let initial_work = initial_work_area();
        let (init_w, init_h) = scaled_size(initial_scale);
        let (init_x, init_y) = bottom_right_in(initial_work, init_w, init_h, initial_scale);

        // SAFETY: `class` is our process-lifetime registered atom, `WINDOW_TITLE` is
        // NUL-terminated `'static` UTF-16, and the popup is created hidden and unowned
        // on the UI thread with no creation payload.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class as usize as *const u16,
                WINDOW_TITLE.as_ptr(),
                WS_POPUP | WS_CLIPCHILDREN,
                init_x,
                init_y,
                init_w,
                init_h,
                null_mut(),
                null_mut(),
                module_handle(),
                null_mut(),
            )
        };
        if hwnd.is_null() {
            return None;
        }

        let mut scale = dpi_scale(hwnd);
        let (mut w, mut h) = scaled_size(scale);
        let work = monitor_work_area(hwnd).unwrap_or(initial_work);
        let (x, y) = bottom_right_in(work, w, h, scale);

        // Position and size before attaching `GWLP_USERDATA` so `new` never invokes
        // `notify` reentrantly before returning `Self`.
        // SAFETY: `hwnd` is live on this thread and hidden.
        unsafe {
            SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let final_scale = dpi_scale(hwnd);
        if (final_scale - scale).abs() > f32::EPSILON {
            scale = final_scale;
            (w, h) = scaled_size(scale);
            let work = monitor_work_area(hwnd).unwrap_or(work);
            let (x, y) = bottom_right_in(work, w, h, scale);
            // SAFETY: `hwnd` is live on this thread and hidden.
            unsafe {
                SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }

        set_window_corners(hwnd as isize, Corners::Round);

        let state = Rc::new(State {
            hwnd: Cell::new(hwnd),
            alive: Cell::new(true),
            scale: Cell::new(scale),
            dark: Cell::new(None),
            pinned: Cell::new(None),
            pressed: Cell::new(None),
            icon_big: Cell::new(null_mut()),
            icon_small: Cell::new(null_mut()),
            bitmap: RefCell::new(None),
            notify: Box::new(notify),
        });

        let raw = Rc::into_raw(Rc::clone(&state));
        // SAFETY: `hwnd` was just created on this thread and `raw` owns a strong `Rc`
        // reference that `WM_NCDESTROY` will reclaim. If `SetWindowLongPtrW` fails, we
        // reclaim `raw` immediately before destroying `hwnd`.
        let attached = unsafe {
            SetLastError(0);
            let old = SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
            old != 0 || GetLastError() == 0
        };
        if !attached {
            // SAFETY: `SetWindowLongPtrW` failed so Win32 never took ownership of `raw`.
            unsafe {
                drop(Rc::from_raw(raw));
                DestroyWindow(hwnd);
            }
            return None;
        }

        apply_window_icons(hwnd, &state, window_dpi(hwnd));

        Some(Self { state })
    }

    pub(super) fn scale(&self) -> f32 {
        self.state.scale.get()
    }

    pub(super) fn cancel_primary(&self) {
        if self.state.pressed.get() == Some(Action::Primary)
            && let Some(hwnd) = self.live_hwnd()
        {
            self.cancel_capture(hwnd);
        }
    }

    pub(super) fn present(&self, bitmap: Bitmap, dark: bool, pinned: bool, visible: bool) {
        let Some(hwnd) = self.live_hwnd() else {
            return;
        };

        let (target_w, target_h) = match (i32::try_from(bitmap.width), i32::try_from(bitmap.height))
        {
            (Ok(w), Ok(h)) if w > 0 && h > 0 => (w, h),
            _ => (0, 0),
        };

        // Store the bitmap and drop the borrow before any Win32 call that may
        // synchronously re-enter `wnd_proc`.
        if let Ok(mut slot) = self.state.bitmap.try_borrow_mut() {
            *slot = Some(bitmap);
        }

        if self.state.dark.get() != Some(dark) {
            self.state.dark.set(Some(dark));
            style_window(hwnd as isize, dark);
        }

        let pinned_changed = self.state.pinned.get() != Some(pinned);
        self.state.pinned.set(Some(pinned));

        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` was verified live on this thread; `client` is a valid out-param.
        let size_changed = target_w > 0
            && target_h > 0
            && unsafe { GetClientRect(hwnd, &mut client) } != 0
            && (client.right != target_w || client.bottom != target_h);

        // SAFETY: `hwnd` was verified live on this thread.
        let was_visible = unsafe { IsWindowVisible(hwnd) } != 0;
        let showing = visible && !was_visible;

        if showing {
            let (check_w, check_h) = if target_w > 0 && target_h > 0 {
                (target_w, target_h)
            } else {
                scaled_size(self.state.scale.get())
            };
            ensure_header_on_screen(hwnd, self.state.scale.get(), check_w, check_h);
        }

        if size_changed || pinned_changed || showing {
            let after = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let mut flags = SWP_NOMOVE | SWP_NOACTIVATE;
            if !size_changed {
                flags |= SWP_NOSIZE;
            }
            if !pinned_changed && !showing {
                flags |= SWP_NOZORDER;
            }
            if showing {
                flags |= SWP_SHOWWINDOW;
            }
            // SAFETY: `hwnd` is live on this thread and no `RefCell` borrow is held.
            unsafe {
                SetWindowPos(hwnd, after, 0, 0, target_w, target_h, flags);
            }
        }

        let Some(hwnd) = self.live_hwnd() else {
            return;
        };

        if visible {
            // SAFETY: `hwnd` was re-verified live on this thread and no `RefCell` borrow is
            // held. `UpdateWindow` synchronously delivers `WM_PAINT` to blit the new bitmap.
            unsafe {
                InvalidateRect(hwnd, null(), 0);
                UpdateWindow(hwnd);
            }
        } else {
            self.cancel_capture(hwnd);
            if was_visible {
                // SAFETY: `hwnd` was re-verified live on this thread.
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
    }

    pub(super) fn show(&self, visible: bool) {
        let Some(hwnd) = self.live_hwnd() else {
            return;
        };
        // SAFETY: `hwnd` was verified live on this thread.
        let was_visible = unsafe { IsWindowVisible(hwnd) } != 0;
        if visible {
            if !was_visible {
                let (w, h) = client_or_scaled_size(hwnd, self.state.scale.get());
                ensure_header_on_screen(hwnd, self.state.scale.get(), w, h);
                let after = if self.state.pinned.get().unwrap_or(true) {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                };
                // SAFETY: `hwnd` is live on this thread and no `RefCell` borrow is held.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        after,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                if let Some(hwnd) = self.live_hwnd() {
                    // SAFETY: `hwnd` was re-verified live on this thread.
                    unsafe {
                        InvalidateRect(hwnd, null(), 0);
                        UpdateWindow(hwnd);
                    }
                }
            }
        } else {
            self.cancel_capture(hwnd);
            if was_visible {
                // SAFETY: `hwnd` is live on this thread.
                unsafe {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
        }
    }

    fn live_hwnd(&self) -> Option<HWND> {
        if !self.state.alive.get() {
            return None;
        }
        let hwnd = self.state.hwnd.get();
        if hwnd.is_null() {
            return None;
        }
        // SAFETY: `IsWindow` safely validates any HWND value on this thread.
        if unsafe { IsWindow(hwnd) } == 0 {
            self.state.hwnd.set(null_mut());
            return None;
        }
        Some(hwnd)
    }

    fn cancel_capture(&self, hwnd: HWND) {
        self.state.pressed.set(None);
        release_capture_if_owned(hwnd);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.state.alive.set(false);
        self.state.pressed.set(None);
        if let Ok(mut slot) = self.state.bitmap.try_borrow_mut() {
            *slot = None;
        }
        let hwnd = self.state.hwnd.get();
        if !hwnd.is_null() {
            release_capture_if_owned(hwnd);
            // SAFETY: `Window` is `!Send` (holds `Rc`), so `drop` runs on the UI thread
            // that created `hwnd`. `DestroyWindow` synchronously dispatches `WM_NCDESTROY`,
            // which zeroes `GWLP_USERDATA`, clears `state.hwnd`, and drops the window's `Rc`.
            unsafe {
                if IsWindow(hwnd) != 0 {
                    DestroyWindow(hwnd);
                }
            }
        }
    }
}

fn module_handle() -> HINSTANCE {
    // SAFETY: Passing NULL returns the process executable's `HINSTANCE`.
    unsafe { GetModuleHandleW(null()) }
}

fn metric_for_dpi(index: i32, dpi: u32) -> i32 {
    // SAFETY: `GetSystemMetricsForDpi` and `GetSystemMetrics` take integer metric IDs only.
    unsafe {
        if dpi != 0 {
            let scaled = GetSystemMetricsForDpi(index, dpi);
            if scaled > 0 {
                return scaled;
            }
        }
        GetSystemMetrics(index)
    }
}

fn load_app_icon(cx_metric: i32, cy_metric: i32, dpi: u32, shared: bool) -> HICON {
    let hinstance = module_handle();
    if hinstance.is_null() {
        return null_mut();
    }
    let resource = APP_ICON_RESOURCE_ID as usize as *const u16;
    let base_flags = if shared { LR_SHARED } else { 0 };
    let cx = metric_for_dpi(cx_metric, dpi);
    let cy = metric_for_dpi(cy_metric, dpi);
    // SAFETY: `hinstance` is the current module and `resource` is an integer resource ID.
    let icon = if cx > 0 && cy > 0 {
        unsafe { LoadImageW(hinstance, resource, IMAGE_ICON, cx, cy, base_flags) }
    } else {
        null_mut()
    };
    let icon = if !icon.is_null() {
        icon
    } else {
        // SAFETY: Fallback to default resource size when the explicit metric size is unavailable.
        unsafe {
            LoadImageW(
                hinstance,
                resource,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | base_flags,
            )
        }
    };
    icon as HICON
}

fn apply_window_icons(hwnd: HWND, state: &State, dpi: u32) {
    let big = load_app_icon(SM_CXICON, SM_CYICON, dpi, false);
    if !big.is_null() {
        // SAFETY: `hwnd` is live on this thread and `big` is a valid owned `HICON`.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, big as LPARAM);
        }
        let old = state.icon_big.replace(big);
        if !old.is_null() {
            // SAFETY: `old` is no longer attached to `hwnd` and was owned by `state`.
            unsafe {
                DestroyIcon(old);
            }
        }
    }
    let small = load_app_icon(SM_CXSMICON, SM_CYSMICON, dpi, false);
    if !small.is_null() {
        // SAFETY: `hwnd` is live on this thread and `small` is a valid owned `HICON`.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, small as LPARAM);
        }
        let old = state.icon_small.replace(small);
        if !old.is_null() {
            // SAFETY: `old` is no longer attached to `hwnd` and was owned by `state`.
            unsafe {
                DestroyIcon(old);
            }
        }
    }
}

fn register_class() -> Option<u16> {
    static CLASS: OnceLock<u16> = OnceLock::new();
    let atom = *CLASS.get_or_init(|| {
        let hinstance = module_handle();
        // SAFETY: `IDC_ARROW` is a predefined system cursor resource.
        let cursor = unsafe { LoadCursorW(null_mut(), IDC_ARROW) };
        let icon_big = load_app_icon(SM_CXICON, SM_CYICON, 0, true);
        let icon_small = load_app_icon(SM_CXSMICON, SM_CYSMICON, 0, true);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: icon_big,
            hCursor: cursor,
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: CLASS_NAME.as_ptr(),
            hIconSm: icon_small,
        };
        // SAFETY: `CLASS_NAME` and `wnd_proc` live for the entire process; `hIcon` and
        // `hIconSm` are shared module resources (`LR_SHARED`) owned by the OS for the
        // process lifetime and must not be destroyed.
        unsafe { RegisterClassExW(&wc) }
    });
    (atom != 0).then_some(atom)
}

fn window_dpi(hwnd: HWND) -> u32 {
    let dpi = if !hwnd.is_null() {
        // SAFETY: `hwnd` is a live window on this thread.
        unsafe { GetDpiForWindow(hwnd) }
    } else {
        0
    };
    if dpi != 0 {
        return dpi;
    }
    // SAFETY: `GetDC(null_mut())` queries the screen DC and is released immediately.
    unsafe {
        let dc = GetDC(null_mut());
        let px = if !dc.is_null() {
            let value = GetDeviceCaps(dc, LOGPIXELSX as i32);
            ReleaseDC(null_mut(), dc);
            value
        } else {
            96
        };
        if px > 0 { px as u32 } else { 96 }
    }
}

fn dpi_scale(hwnd: HWND) -> f32 {
    (window_dpi(hwnd) as f32 / 96.0).clamp(0.5, 8.0)
}

fn scaled_size(scale: f32) -> (i32, i32) {
    (
        (WIDTH_DIP * scale).round().max(1.0) as i32,
        (HEIGHT_DIP * scale).round().max(1.0) as i32,
    )
}

fn client_or_scaled_size(hwnd: HWND, scale: f32) -> (i32, i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` is live on this thread and `rect` is a valid out-parameter.
    if unsafe { GetClientRect(hwnd, &mut rect) } != 0 && rect.right > 0 && rect.bottom > 0 {
        (rect.right, rect.bottom)
    } else {
        scaled_size(scale)
    }
}

fn monitor_work_area(hwnd: HWND) -> Option<RECT> {
    // SAFETY: `hwnd` is valid on this thread; `MONITORINFO.cbSize` is initialized before call.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcWork)
    }
}

fn initial_work_area() -> RECT {
    // SAFETY: Queries foreground or primary monitor work area via initialized out-structs.
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_null()
            && let Some(work) = monitor_work_area(fg)
        {
            return work;
        }
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if !primary.is_null() {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                rcWork: RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                dwFlags: 0,
            };
            if GetMonitorInfoW(primary, &mut info) != 0 {
                return info.rcWork;
            }
        }
        let mut work = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) != 0 {
            return work;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    }
}

fn bottom_right_in(work: RECT, width: i32, height: i32, scale: f32) -> (i32, i32) {
    let margin = (MARGIN_DIP * scale).round() as i32;
    let max_x = work.right.saturating_sub(width);
    let max_y = work.bottom.saturating_sub(height);
    let x = work
        .right
        .saturating_sub(width)
        .saturating_sub(margin)
        .clamp(work.left, max_x.max(work.left));
    let y = work
        .bottom
        .saturating_sub(height)
        .saturating_sub(margin)
        .clamp(work.top, max_y.max(work.top));
    (x, y)
}

fn ensure_header_on_screen(hwnd: HWND, scale: f32, width: i32, height: i32) {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `hwnd` is live on this thread and `rect` is a valid out-parameter.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return;
    }
    let Some(work) = monitor_work_area(hwnd) else {
        return;
    };
    let header_px = (HEADER_DIP * scale).round().max(24.0) as i32;
    let grab_x = header_px.min(width);
    let reachable = rect.left + grab_x <= work.right
        && rect.right - grab_x >= work.left
        && rect.top >= work.top
        && rect.top + header_px.min(24) <= work.bottom;
    if reachable {
        return;
    }
    let max_x = work.right.saturating_sub(width).max(work.left);
    let max_y = work.bottom.saturating_sub(height).max(work.top);
    let x = rect.left.clamp(work.left, max_x);
    let y = rect.top.clamp(work.top, max_y);
    // SAFETY: `hwnd` is live on this thread and no `RefCell` borrow is held.
    unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn release_capture_if_owned(hwnd: HWND) {
    // SAFETY: Only releases capture when this thread's capture window is `hwnd`.
    unsafe {
        if GetCapture() == WinHwnd(hwnd) {
            let _ = ReleaseCapture();
        }
    }
}

fn client_dip(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let px_x = (lparam & 0xffff) as u16 as i16 as f32;
    let px_y = ((lparam >> 16) & 0xffff) as u16 as i16 as f32;
    let scale = scale.max(0.5);
    (px_x / scale, px_y / scale)
}

fn screen_lparam(hwnd: HWND, lparam: LPARAM) -> LPARAM {
    let mut pt = POINT {
        x: (lparam & 0xffff) as u16 as i16 as i32,
        y: ((lparam >> 16) & 0xffff) as u16 as i16 as i32,
    };
    // SAFETY: `hwnd` is live on this thread and `pt` is a valid in/out parameter.
    unsafe {
        ClientToScreen(hwnd, &mut pt);
    }
    (((pt.y as u16 as u32) << 16) | (pt.x as u16 as u32)) as isize
}

fn clone_state(hwnd: HWND) -> Option<Rc<State>> {
    // SAFETY: `GWLP_USERDATA` is either zero or a pointer produced by `Rc::into_raw` on
    // this thread, remaining valid until `WM_NCDESTROY` zeroes it and reclaims the `Rc`.
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        if ptr.is_null() {
            return None;
        }
        Rc::increment_strong_count(ptr);
        Some(Rc::from_raw(ptr))
    }
}

fn emit(state: &State, action: Action) {
    if state.alive.get() {
        (state.notify)(action);
    }
}

fn paint_bitmap(dc: HDC, dst_w: i32, dst_h: i32, bmp: &Bitmap) {
    if dc.is_null() || dst_w <= 0 || dst_h <= 0 || bmp.width == 0 || bmp.height == 0 {
        return;
    }
    let (Ok(src_w), Ok(src_h)) = (i32::try_from(bmp.width), i32::try_from(bmp.height)) else {
        return;
    };
    let Some(expected) = (bmp.width as usize)
        .checked_mul(bmp.height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return;
    };
    if bmp.pixels.len() < expected {
        return;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: src_w,
            biHeight: -src_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbReserved: 0,
        }],
    };
    // SAFETY: `dc` is a valid device context for this paint; `bmp.pixels` holds at least
    // `src_w * src_h * 4` bytes of top-down 8-bit BGRA matching the `BI_RGB` header above.
    unsafe {
        if dst_w == src_w && dst_h == src_h {
            SetDIBitsToDevice(
                dc,
                0,
                0,
                bmp.width,
                bmp.height,
                0,
                0,
                0,
                bmp.height,
                bmp.pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        } else {
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(
                dc,
                0,
                0,
                dst_w,
                dst_h,
                0,
                0,
                src_w,
                src_h,
                bmp.pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
}

// SAFETY: Registered with Win32 for `CLASS_NAME`. Each invocation clones its own `Rc<State>`
// before running any Win32 call or callback, and `WM_NCDESTROY` zeroes `GWLP_USERDATA` and
// reclaims the window's `Rc<State>` reference once.
unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: `WM_NCDESTROY` is the final message for `hwnd`. Zero `GWLP_USERDATA`
        // first so no subsequent lookup can clone it, then reclaim the window's `Rc`.
        let ptr = unsafe {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            ptr
        };
        if !ptr.is_null() {
            // SAFETY: Matches the single `Rc::into_raw` stored in `Window::new`.
            let state = unsafe { Rc::from_raw(ptr) };
            state.alive.set(false);
            state.hwnd.set(null_mut());
            state.pressed.set(None);
            if let Ok(mut slot) = state.bitmap.try_borrow_mut() {
                *slot = None;
            }
            drop(state);
        }
        // SAFETY: Pass final teardown through to `DefWindowProcW`.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let Some(state) = clone_state(hwnd) else {
        // SAFETY: No attached state yet (e.g. messages during `CreateWindowExW`).
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    };

    match msg {
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_NCLBUTTONDBLCLK => 0,
        WM_PAINT => {
            // SAFETY: `BeginPaint` and `EndPaint` share one local `PAINTSTRUCT`. The
            // bitmap borrow is scoped solely around the non-reentrant GDI blit.
            unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut client = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if !dc.is_null()
                    && GetClientRect(hwnd, &mut client) != 0
                    && let Ok(guard) = state.bitmap.try_borrow()
                    && let Some(bmp) = guard.as_ref()
                {
                    paint_bitmap(dc, client.right, client.bottom, bmp);
                }
                EndPaint(hwnd, &ps);
            }
            0
        }
        WM_PRINTCLIENT => {
            let dc = wparam as HDC;
            let mut client = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: `wparam` is the caller-provided output DC for `WM_PRINTCLIENT`.
            if !dc.is_null()
                && unsafe { GetClientRect(hwnd, &mut client) } != 0
                && let Ok(guard) = state.bitmap.try_borrow()
                && let Some(bmp) = guard.as_ref()
            {
                paint_bitmap(dc, client.right, client.bottom, bmp);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (dip_x, dip_y) = client_dip(lparam, state.scale.get());
            if let Some(action) = super::hit(dip_x, dip_y) {
                state.pressed.set(Some(action));
                // SAFETY: `hwnd` is live on this thread; no `RefCell` borrow is held.
                unsafe {
                    SetCapture(WinHwnd(hwnd));
                }
            } else if (0.0..HEADER_DIP).contains(&dip_y) {
                state.pressed.set(None);
                let screen = screen_lparam(hwnd, lparam);
                // SAFETY: Releases any mouse capture and initiates native header drag.
                // `state` stays alive via our local `Rc` even if the modal move loop
                // dispatches messages that destroy `Window`.
                unsafe {
                    let _ = ReleaseCapture();
                    SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, screen);
                }
            } else {
                state.pressed.set(None);
            }
            0
        }
        WM_LBUTTONUP => {
            let pressed = state.pressed.replace(None);
            if let Some(expected) = pressed {
                release_capture_if_owned(hwnd);
                let (dip_x, dip_y) = client_dip(lparam, state.scale.get());
                if let Some(actual) = super::hit(dip_x, dip_y)
                    && expected == actual
                {
                    emit(&state, actual);
                }
            }
            0
        }
        WM_CAPTURECHANGED => {
            state.pressed.set(None);
            0
        }
        WM_CANCELMODE => {
            state.pressed.set(None);
            // SAFETY: Forward `WM_CANCELMODE` after clearing local capture state.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            if (lparam & 0xffff) as u32 == HTCLIENT {
                let mut pt = POINT { x: 0, y: 0 };
                let hit =
                    // SAFETY: `GetCursorPos` and `ScreenToClient` write into local `pt`.
                    unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 }
                        .then(|| {
                            let scale = state.scale.get().max(0.5);
                            super::hit(pt.x as f32 / scale, pt.y as f32 / scale)
                        })
                        .flatten();
                let cursor_id = if hit.is_some() { IDC_HAND } else { IDC_ARROW };
                // SAFETY: `cursor_id` is a predefined system cursor resource.
                unsafe {
                    let cursor = LoadCursorW(null_mut(), cursor_id);
                    if !cursor.is_null() {
                        SetCursor(cursor);
                    }
                }
                return 1;
            }
            // SAFETY: Non-client cursor handling goes to `DefWindowProcW`.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xffff) as u32;
            let effective_dpi = if new_dpi != 0 {
                new_dpi
            } else {
                window_dpi(hwnd)
            };
            let new_scale = (effective_dpi as f32 / 96.0).clamp(0.5, 8.0);
            state.scale.set(new_scale);
            apply_window_icons(hwnd, &state, effective_dpi);
            let (w, h) = scaled_size(new_scale);
            if lparam != 0 {
                // SAFETY: Windows guarantees `lparam` points to a valid suggested `RECT`
                // for the duration of `WM_DPICHANGED`.
                let suggested = unsafe { *(lparam as *const RECT) };
                // SAFETY: `hwnd` is live on this thread and no `RefCell` borrow is held.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        suggested.left,
                        suggested.top,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            } else {
                // SAFETY: `hwnd` is live on this thread and no `RefCell` borrow is held.
                unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        0,
                        0,
                        w,
                        h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            emit(&state, Action::Redraw);
            0
        }
        WM_KEYDOWN => {
            if wparam == VK_ESCAPE.0 as usize {
                emit(&state, Action::Close);
                return 0;
            }
            // SAFETY: Pass other keys through to `DefWindowProcW`.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            if state.alive.get() {
                emit(&state, Action::Close);
                0
            } else {
                // SAFETY: Already tearing down; allow default destruction.
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        // SAFETY: Pass unhandled messages through with their original arguments.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
