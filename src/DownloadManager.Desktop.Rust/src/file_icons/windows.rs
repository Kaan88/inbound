use super::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ptr::null_mut,
    sync::mpsc,
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::{
        Shell::*,
        WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx},
    },
};

const LIMIT: usize = 256;
const SIDE: i32 = 32;
struct Cache {
    requests: mpsc::SyncSender<String>,
    results: mpsc::Receiver<(String, Option<Vec<u8>>)>,
    pending: HashSet<String>,
    pixels: HashMap<String, Option<Vec<u8>>>,
}
thread_local! {static CACHE:RefCell<Option<Cache>>=const {RefCell::new(None)};}

pub(crate) fn start(wake: impl Fn() + Send + 'static) {
    let (requests, queue) = mpsc::sync_channel::<String>(64);
    let (send, results) = mpsc::channel();
    if std::thread::Builder::new()
        .name("file-types".into())
        .spawn(move || {
            // SAFETY: this dedicated thread owns its apartment until the UI exits.
            if unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) } < 0 {
                return;
            }
            while let Ok(first) = queue.recv() {
                for key in std::iter::once(first).chain(queue.try_iter().take(7)) {
                    let icon = lookup(&key);
                    if send.send((key, icon)).is_err() {
                        break;
                    }
                }
                wake();
            }
            unsafe { CoUninitialize() };
        })
        .is_ok()
    {
        CACHE.set(Some(Cache {
            requests,
            results,
            pending: HashSet::new(),
            pixels: HashMap::new(),
        }));
    }
}

pub(super) fn paint(p: &mut Painter<'_>, dst: Rect, name: &str, folder: bool) -> bool {
    CACHE.with_borrow_mut(|slot| {
        let Some(cache) = slot else { return false };
        while let Ok((key, icon)) = cache.results.try_recv() {
            cache.pending.remove(&key);
            if cache.pixels.len() >= LIMIT {
                cache.pixels.clear();
            }
            cache.pixels.insert(key, icon);
        }
        let key = association(name, folder);
        match cache.pixels.get(&key) {
            Some(Some(rgba)) => {
                p.image(rgba, SIDE as u32, SIDE as u32, dst, 0., 1.);
                true
            }
            Some(None) => false,
            None => {
                if !cache.pending.contains(&key) && cache.requests.try_send(key.clone()).is_ok() {
                    cache.pending.insert(key);
                }
                false
            }
        }
    })
}

fn lookup(key: &str) -> Option<Vec<u8>> {
    let name: Vec<_> = key.encode_utf16().chain([0]).collect();
    let attrs = if key == "folder" {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    // SAFETY: NUL-terminated synthetic name, correctly sized output. No
    // path is resolved. SHGFI_ICON transfers ownership of the icon to us.
    unsafe {
        let mut info: SHFILEINFOW = std::mem::zeroed();
        if SHGetFileInfoW(
            name.as_ptr(),
            attrs,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_USEFILEATTRIBUTES,
        ) == 0
            || info.hIcon.is_null()
        {
            return None;
        }
        let rgba = raster(info.hIcon);
        DestroyIcon(info.hIcon);
        rgba
    }
}

fn raster(icon: windows_sys::Win32::UI::WindowsAndMessaging::HICON) -> Option<Vec<u8>> {
    // Render over black and white to recover straight alpha for both
    // legacy mask icons and modern premultiplied BGRA icons.
    let mut rgba = vec![0u8; (SIDE * SIDE * 4) as usize];
    // SAFETY: the DC, selected top-down 32-bit DIB and pixel pointer stay
    // on this thread. Flush before CPU reads, and deselect before deleting.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = SIDE;
        bmi.bmiHeader.biHeight = -SIDE;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bitmap);
        let ok = !old.is_null()
            && (0..2).all(|pass| {
                bits.cast::<u8>()
                    .write_bytes(if pass == 0 { 0 } else { 255 }, rgba.len());
                if DrawIconEx(dc, 0, 0, icon, SIDE, SIDE, 0, null_mut(), DI_NORMAL) == 0
                    || GdiFlush() == 0
                {
                    return false;
                }
                let src = std::slice::from_raw_parts(bits.cast::<u8>(), rgba.len());
                if pass == 0 {
                    rgba.copy_from_slice(src)
                } else {
                    for (dst, white) in rgba
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0.iter())
                    {
                        let a = 255 - white[1].saturating_sub(dst[1]);
                        dst.swap(0, 2);
                        dst[3] = a;
                        if a != 0 {
                            for c in &mut dst[..3] {
                                *c = ((u32::from(*c) * 255) / u32::from(a)).min(255) as u8
                            }
                        }
                    }
                }
                true
            });
        if !old.is_null() {
            SelectObject(dc, old);
        }
        DeleteObject(bitmap);
        DeleteDC(dc);
        ok.then_some(rgba)
    }
}

#[test]
fn shell_returns_distinct_folder_and_document_with_transparency() {
    std::thread::spawn(|| {
        unsafe { assert!(CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED as u32) >= 0) }
        let folder = lookup("folder").unwrap();
        let file = lookup("file.txt").unwrap();
        unsafe { CoUninitialize() }
        assert_ne!(folder, file);
        for icon in [folder, file] {
            assert!(icon.as_chunks::<4>().0.iter().any(|px| px[3] == 0));
            assert!(icon.as_chunks::<4>().0.iter().any(|px| px[3] > 240));
        }
    })
    .join()
    .unwrap();
}
