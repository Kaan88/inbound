//! Windows-only outbound drag. Like mdfile's s3-ole spike, enter the nested
//! message pump *after* the winit handler returns. The Shell supplies the
//! file data object and drop source; never offer a move of a downloaded file.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    path::{Component, Path, Prefix},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{
            Com::IDataObject,
            Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, OleInitialize, OleUninitialize},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            Shell::{
                BHID_DataObject, DefSubclassProc, IShellItem, RemoveWindowSubclass,
                SHCreateItemFromParsingName, SHDoDragDrop, SetWindowSubclass,
            },
            WindowsAndMessaging::{PostMessageW, WM_APP, WM_NCDESTROY},
        },
    },
    core::{HSTRING, Result},
};

const START: u32 = WM_APP + 0x496;
const ID: usize = 0x49444d;
thread_local! {static PENDING:RefCell<Option<(HWND,String)>>=const{RefCell::new(None)};}

fn local_file(path: &str) -> bool {
    let p = Path::new(path);
    !path.contains('\0')
        && p.is_absolute()
        && p.file_name().is_some()
        && matches!(p.components().next(),Some(Component::Prefix(d)) if matches!(d.kind(),Prefix::Disk(_)))
}

pub fn begin(window: &impl HasWindowHandle, path: &str) -> bool {
    if !local_file(path) {
        return false;
    }
    let Some(RawWindowHandle::Win32(raw)) = window.window_handle().ok().map(|h| h.as_raw()) else {
        return false;
    };
    let hwnd = HWND(raw.hwnd.get() as _);
    PENDING.with(|slot| {
        if slot.borrow().is_some() {
            return false;
        }
        // SAFETY: the host owns this window on this thread, and no pointer
        // crosses the queue. An unsolicited message cannot supply a path.
        unsafe {
            if !SetWindowSubclass(hwnd, Some(dispatch), ID, 0).as_bool() {
                return false;
            }
            *slot.borrow_mut() = Some((hwnd, path.to_owned()));
            if PostMessageW(Some(hwnd), START, WPARAM(0), LPARAM(0)).is_err() {
                slot.borrow_mut().take();
                let _ = RemoveWindowSubclass(hwnd, Some(dispatch), ID);
                return false;
            }
        }
        true
    })
}

unsafe extern "system" fn dispatch(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == START || msg == WM_NCDESTROY {
        // SAFETY: remove before reentering the window's message pump.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(dispatch), ID) };
        let _ = std::panic::catch_unwind(|| {
            let pending = PENDING.with(|s| s.borrow_mut().take());
            if msg == START
                && let Some((target, path)) = pending
                && hwnd == target
            {
                let _ = perform(hwnd, &path);
            }
        });
        if msg == START {
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

fn shell_data(path: &str) -> Result<IDataObject> {
    // SAFETY: both callers hold an initialized apartment for the data lifetime.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        item.BindToHandler(None, &BHID_DataObject)
    }
}

fn perform(hwnd: HWND, path: &str) -> Result<()> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    // SAFETY: runs on the window thread. Each successful OleInitialize
    // is balanced after dropping the COM interfaces, including on errors.
    unsafe {
        OleInitialize(None)?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { OleUninitialize() }
            }
        }
        let _apartment = Apartment;
        let data = shell_data(path)?;
        if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_LINK)?;
        }
        Ok(())
    }
}

#[test]
#[ignore = "invokes the Windows Shell drop target on a disposable directory"]
fn shell_folder_copy_and_cancel() -> Result<()> {
    use std::fs;
    use windows::Win32::{
        Foundation::POINTL,
        System::{
            Ole::IDropTarget,
            SystemServices::{MK_CONTROL, MK_LBUTTON},
        },
        UI::Shell::BHID_SFUIObject,
    };
    let root = std::env::temp_dir().join(format!("inbound-ole-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let folder = root.join("target");
    fs::create_dir(&folder).unwrap();
    let source = root.join("Inbound-drag-test.txt");
    let copy = folder.join("Inbound-drag-test.txt");
    let bytes = b"Inbound Explorer drag test\r\n";
    fs::write(&source, bytes).unwrap();
    // SAFETY: all COM values are scoped to this STA. No global mouse or clipboard input.
    unsafe {
        OleInitialize(None)?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { OleUninitialize() }
            }
        }
        let _apartment = Apartment;
        let data = shell_data(source.to_str().unwrap())?;
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None)?;
        let target: IDropTarget = item.BindToHandler(None, &BHID_SFUIObject)?;
        let point = POINTL::default();
        let mut effect = DROPEFFECT_COPY;
        target.DragEnter(&data, MK_CONTROL | MK_LBUTTON, point, &mut effect)?;
        target.DragLeave()?;
        assert!(!copy.exists());
        effect = DROPEFFECT_COPY;
        target.DragEnter(&data, MK_CONTROL | MK_LBUTTON, point, &mut effect)?;
        target.Drop(&data, MK_CONTROL, point, &mut effect)?;
        assert_eq!(effect, DROPEFFECT_COPY);
    }
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    fs::remove_file(copy).unwrap();
    fs::remove_file(source).unwrap();
    fs::remove_dir(folder).unwrap();
    fs::remove_dir(root).unwrap();
    Ok(())
}

#[test]
fn only_local_absolute_paths() {
    assert!(local_file(r"C:\Downloads\file.zip"));
    for path in [
        r"\\server\file.zip",
        r"\\?\GLOBALROOT\foo",
        "C:relative",
        "shell:AppsFolder",
        "C:\\a\0b",
    ] {
        assert!(!local_file(path));
    }
}
