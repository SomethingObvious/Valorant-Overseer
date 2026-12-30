//! Windows' own Open and Save dialogs, for lineup pictures and archives.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FOS_PATHMUSTEXIST, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
    SIGDN_FILESYSPATH,
};
use windows_core::{PCWSTR, w};

/// A chosen file path, or why Windows couldn't hand the choice over.
type Picked = Result<PathBuf, String>;

static CHOSEN: Mutex<Vec<(u64, Picked)>> = Mutex::new(Vec::new());
static IMPORT_ZIP: Mutex<Option<Picked>> = Mutex::new(None);
static EXPORT_ZIP: Mutex<Option<Picked>> = Mutex::new(None);

static OPEN: AtomicBool = AtomicBool::new(false);

/// Asks which pictures to add to `form`, on a thread of its own.
///
/// `wake` runs once some are chosen, and they wait in [`take_pictures`]. A
/// second dialog doesn't open while one is up.
pub fn pick_pictures(form: u64, wake: impl FnOnce() + Send + 'static) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let owner = crate::window::window().0 as isize;
    let _dialog = std::thread::spawn(move || {
        let picked: Vec<Picked> = match chosen(owner) {
            Ok(paths) => paths.into_iter().map(Ok).collect(),
            Err(why) if why.code() == ERROR_CANCELLED.to_hresult() => Vec::new(),
            Err(why) => vec![Err(why.message())],
        };
        OPEN.store(false, Ordering::Release);
        if picked.is_empty() {
            return;
        }
        if let Ok(mut kept) = CHOSEN.lock() {
            kept.extend(picked.into_iter().map(|one| (form, one)));
        }
        wake();
    });
}

/// The pictures chosen for `form` since the last look, or why there are none.
#[must_use]
pub fn take_pictures(form: u64) -> Vec<Picked> {
    CHOSEN
        .lock()
        .map(|mut kept| {
            kept.extract_if(.., |(of, _)| *of == form)
                .map(|(_, one)| one)
                .collect()
        })
        .unwrap_or_default()
}

/// Asks which lineup zip archive to import, on a thread of its own.
///
/// `wake` runs once a file is chosen, and the result waits in [`take_lineup_zip`].
pub fn pick_lineup_zip(wake: impl FnOnce() + Send + 'static) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let owner = crate::window::window().0 as isize;
    let _dialog = std::thread::spawn(move || {
        let picked = match chosen_zip(owner) {
            Ok(path) => Some(Ok(path)),
            Err(why) if why.code() == ERROR_CANCELLED.to_hresult() => None,
            Err(why) => Some(Err(why.message())),
        };
        OPEN.store(false, Ordering::Release);
        let Some(picked) = picked else {
            return;
        };
        if let Ok(mut slot) = IMPORT_ZIP.lock() {
            *slot = Some(picked);
        }
        wake();
    });
}

/// The lineup archive chosen to import since the last look, if any.
#[must_use]
pub fn take_lineup_zip() -> Option<Picked> {
    IMPORT_ZIP.lock().ok().and_then(|mut slot| slot.take())
}

/// Asks where to save an exported lineup zip archive, on a thread of its own.
///
/// `wake` runs once a location is chosen, and the result waits in [`take_export_zip`].
pub fn save_lineup_zip(default_name: String, wake: impl FnOnce() + Send + 'static) {
    if OPEN.swap(true, Ordering::AcqRel) {
        return;
    }
    let owner = crate::window::window().0 as isize;
    let _dialog = std::thread::spawn(move || {
        let picked = match saved_zip(owner, &default_name) {
            Ok(path) => Some(Ok(path)),
            Err(why) if why.code() == ERROR_CANCELLED.to_hresult() => None,
            Err(why) => Some(Err(why.message())),
        };
        OPEN.store(false, Ordering::Release);
        let Some(picked) = picked else {
            return;
        };
        if let Ok(mut slot) = EXPORT_ZIP.lock() {
            *slot = Some(picked);
        }
        wake();
    });
}

/// The destination chosen for an exported lineup archive since the last look.
#[must_use]
pub fn take_export_zip() -> Option<Picked> {
    EXPORT_ZIP.lock().ok().and_then(|mut slot| slot.take())
}

fn chosen_zip(owner: isize) -> windows_core::Result<PathBuf> {
    let owner = HWND(owner as *mut c_void);
    // SAFETY: COM is initialized on this thread before creating the dialog and
    // uninitialized after dropping it; the display name buffer is copied before
    // freeing it with CoTaskMemFree.
    unsafe {
        let _apartment = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> windows_core::Result<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetTitle(w!("Import Lineups"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("Lineup Archives"),
                pszSpec: w!("*.zip"),
            }])?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
            dialog.Show((!owner.is_invalid()).then_some(owner))?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast_const().cast()));
            Ok(PathBuf::from(path?))
        })();
        CoUninitialize();
        picked
    }
}

fn saved_zip(owner: isize, default_name: &str) -> windows_core::Result<PathBuf> {
    let owner = HWND(owner as *mut c_void);
    let wide: Vec<u16> = default_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: COM is initialized on this thread before creating the dialog and
    // uninitialized after dropping it; `wide` is NUL-terminated and outlives
    // SetFileName; the display name buffer is freed with CoTaskMemFree.
    unsafe {
        let _apartment = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> windows_core::Result<PathBuf> {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetTitle(w!("Export All Lineups"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("Lineup Archive"),
                pszSpec: w!("*.zip"),
            }])?;
            dialog.SetDefaultExtension(w!("zip"))?;
            dialog.SetFileName(PCWSTR(wide.as_ptr()))?;
            dialog.SetOptions(
                dialog.GetOptions()?
                    | FOS_OVERWRITEPROMPT
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST,
            )?;
            dialog.Show((!owner.is_invalid()).then_some(owner))?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast_const().cast()));
            Ok(PathBuf::from(path?))
        })();
        CoUninitialize();
        picked
    }
}

fn chosen(owner: isize) -> windows_core::Result<Vec<PathBuf>> {
    let owner = HWND(owner as *mut c_void);
    // SAFETY: COM is started on this thread before the dialog is made and
    // stopped after the last interface is dropped. The filter strings are
    // static, and each path the dialog hands back is copied before it is
    // freed with the allocator it came from.
    unsafe {
        let _apartment = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> windows_core::Result<Vec<PathBuf>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetTitle(w!("Add Pictures"))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("Pictures"),
                pszSpec: w!("*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif"),
            }])?;
            // A connected phone's items have no path on disk to add.
            dialog.SetOptions(
                dialog.GetOptions()?
                    | FOS_ALLOWMULTISELECT
                    | FOS_FILEMUSTEXIST
                    | FOS_FORCEFILESYSTEM,
            )?;
            dialog.Show((!owner.is_invalid()).then_some(owner))?;
            let items = dialog.GetResults()?;
            let mut paths = Vec::new();
            for at in 0..items.GetCount()? {
                let name = items.GetItemAt(at)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = name.to_string();
                CoTaskMemFree(Some(name.0.cast_const().cast()));
                paths.push(PathBuf::from(path?));
            }
            Ok(paths)
        })();
        CoUninitialize();
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::{CHOSEN, take_pictures};

    #[test]
    fn pictures_go_only_to_the_form_that_asked() {
        CHOSEN
            .lock()
            .unwrap()
            .extend([(1, Ok("a.png".into())), (2, Err("No path.".to_owned()))]);
        assert!(take_pictures(3).is_empty());
        assert_eq!(take_pictures(2), [Err("No path.".to_owned())]);
        assert_eq!(take_pictures(1), [Ok("a.png".into())]);
        assert!(take_pictures(1).is_empty());
    }
}
