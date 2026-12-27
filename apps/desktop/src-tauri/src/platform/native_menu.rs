//! Spacing and theme of the native Windows popup menu that the tray icon opens.
//!
//! Win32 menus have no setting for row height, but a row is at least as tall as its bitmap: one
//! that can't be seen gives the rows the spacing of current apps' menus. Letting the app measure
//! the rows (`HBMMENU_CALLBACK`) would give up the Windows 11 look.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMenuItemCount, GetMenuItemInfoW, HMENU, MENU_ITEM_MASK, MENUITEMINFOW, MFS_DISABLED,
    MFT_SEPARATOR, MIIM_BITMAP, MIIM_FTYPE, MIIM_STATE, SPI_GETHIGHCONTRAST,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetMenuItemInfoW, SystemParametersInfoW, WM_INITMENUPOPUP,
};
use windows::core::{PCSTR, w};

use crate::state::MutexExt;

/// In DIPs. Windows 11 adds 8 around it.
const SPACER_HEIGHT: u32 = 22;

/// The appearance set in Hatoba; `None` follows Windows.
static DARK: Mutex<Option<bool>> = Mutex::new(None);

thread_local! {
    /// By height and color. A menu doesn't own its items' bitmaps: kept for the life of the app,
    /// they stay valid in every menu.
    static SPACERS: RefCell<HashMap<(u32, u32), Option<HBITMAP>>> = RefCell::default();
}

/// Spaces out every menu that `owner` opens. Call it on the thread that owns the window.
pub fn attach(owner: isize) {
    // SAFETY: `on_message` is a subclass procedure and lives forever.
    let attached = unsafe { SetWindowSubclass(HWND(owner as *mut c_void), Some(on_message), 1, 0) };
    if !attached.as_bool() {
        tracing::warn!("the tray menu keeps its default spacing");
    }
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // On each opening: the theme, the scale and the disabled items may have changed.
    if message == WM_INITMENUPOPUP {
        space_out(window, HMENU(wparam.0 as *mut c_void));
    }
    // SAFETY: passes the message on unchanged.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

fn space_out(owner: HWND, menu: HMENU) {
    // SAFETY: `owner` is handling the message, which came with `menu`.
    let (dpi, count) = unsafe { (GetDpiForWindow(owner), GetMenuItemCount(Some(menu))) };
    let height = (SPACER_HEIGHT * dpi.max(96) + 48) / 96;
    let plain = high_contrast();
    // The menu's own background in Windows 11's themes.
    let background = if dark() { 0xFF2C_2C2C } else { 0xFFF9_F9F9 };
    for position in 0..u32::try_from(count).unwrap_or(0) {
        let mut info = item_info(MIIM_FTYPE | MIIM_STATE);
        // SAFETY: `info` has its size set.
        if unsafe { GetMenuItemInfoW(menu, position, true, &mut info) }.is_err()
            || info.fType.contains(MFT_SEPARATOR)
        {
            continue;
        }
        // Windows ignores the alpha of a disabled item's bitmap and would draw a gray line. muda
        // sets only one of the two bits in `MFS_DISABLED`.
        let color = if (info.fState & MFS_DISABLED).0 != 0 {
            background
        } else {
            0
        };
        // High contrast themes have other backgrounds.
        let bitmap = if plain { None } else { spacer(height, color) };
        let info = MENUITEMINFOW {
            hbmpItem: bitmap.unwrap_or_default(),
            ..item_info(MIIM_BITMAP)
        };
        // SAFETY: `info` has its size set, and the bitmap is never freed.
        let _ = unsafe { SetMenuItemInfoW(menu, position, true, &info) };
    }
}

fn item_info(mask: MENU_ITEM_MASK) -> MENUITEMINFOW {
    MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: mask,
        ..Default::default()
    }
}

fn spacer(height: u32, color: u32) -> Option<HBITMAP> {
    SPACERS.with_borrow_mut(|spacers| {
        *spacers
            .entry((height, color))
            .or_insert_with(|| draw_spacer(height, color))
    })
}

/// One pixel wide, in premultiplied ARGB.
fn draw_spacer(height: u32, color: u32) -> Option<HBITMAP> {
    let format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 1,
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    // SAFETY: on success `bits` points at the bitmap's `height` 32-bit pixels.
    unsafe {
        let bitmap = CreateDIBSection(None, &format, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        std::slice::from_raw_parts_mut(bits.cast::<u32>(), height as usize).fill(color);
        Some(bitmap)
    }
}

/// Win32 menus take their theme from the app's mode in uxtheme, which has no public function.
/// tao sets the same mode at startup, to follow Windows. Before Windows 10 1903 the ordinal is
/// another function, and menus keep what tao set.
pub fn set_theme(dark: Option<bool>) {
    type SetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FlushMenuThemes = unsafe extern "system" fn();
    const ALLOW_DARK: i32 = 1;
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;

    if windows_build() < 18362 {
        return;
    }
    let mode = match dark {
        None => ALLOW_DARK,
        Some(true) => FORCE_DARK,
        Some(false) => FORCE_LIGHT,
    };
    // SAFETY: from build 18362 on, these ordinals are functions of these types.
    unsafe {
        let Ok(uxtheme) = GetModuleHandleW(w!("uxtheme.dll")) else {
            return;
        };
        let ordinal = |n: usize| GetProcAddress(uxtheme, PCSTR(n as *const u8));
        let (Some(set_mode), Some(flush)) = (ordinal(135), ordinal(136)) else {
            return;
        };
        std::mem::transmute::<unsafe extern "system" fn() -> isize, SetPreferredAppMode>(set_mode)(
            mode,
        );
        std::mem::transmute::<unsafe extern "system" fn() -> isize, FlushMenuThemes>(flush)();
    }
    *DARK.lock_unpoisoned() = dark;
}

pub(super) fn windows_build() -> u32 {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|key| key.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|build| build.parse().ok())
        .unwrap_or(0)
}

fn dark() -> bool {
    let set = *DARK.lock_unpoisoned();
    set.unwrap_or_else(|| {
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
            .is_ok_and(|light| light == 0)
    })
}

fn high_contrast() -> bool {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is the struct this action fills in, with its size set.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && info.dwFlags.contains(HCF_HIGHCONTRASTON)
}
