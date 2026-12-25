//! Windows' own Open dialog, for choosing a lineup's pictures.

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
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows_core::w;

/// A chosen picture, or why Windows couldn't hand the choice over.
type Picked = Result<PathBuf, String>;

static CHOSEN: Mutex<Vec<(u64, Picked)>> = Mutex::new(Vec::new());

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
