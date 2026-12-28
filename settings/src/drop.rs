//! Takes a video or a folder that the user drops on the window.

use std::cell::Cell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};

use sundown_shared::playlist;
use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
use windows::core::{Ref, Result, implement};

use crate::window::with;

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

#[implement(IDropTarget)]
pub struct Target {
    hwnd: HWND,
    /// What the last `DragEnter` answered.
    effect: Cell<DROPEFFECT>,
}

impl Target {
    pub fn create(hwnd: HWND) -> IDropTarget {
        let effect = Cell::new(DROPEFFECT_NONE);
        Self { hwnd, effect }.into()
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = first_file(data.ok()?).is_some_and(|path| usable(&path));
        let copy = unsafe { *effect }.contains(DROPEFFECT_COPY);
        let take = with(|app| app.drag(files && copy)) == Some(true);
        let answer = if take {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        self.effect.set(answer);
        unsafe { *effect = answer };
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe { *effect &= self.effect.get() };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.effect.set(DROPEFFECT_NONE);
        with(|app| app.drag(false));
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let allowed = self.effect.replace(DROPEFFECT_NONE);
        let copy = unsafe { *effect }.contains(DROPEFFECT_COPY);
        unsafe { *effect = DROPEFFECT_NONE };
        let ready = with(|app| app.drag(copy && allowed == DROPEFFECT_COPY)) == Some(true);
        with(|app| app.drag(false));
        if ready && let Some(path) = first_file(data.ok()?) {
            let _ = unsafe { SetForegroundWindow(self.hwnd) };
            if with(|app| app.dropped(&path)).is_some() {
                unsafe { *effect = DROPEFFECT_COPY };
            }
        }
        Ok(())
    }
}

/// True for what the window takes when it is dropped.
fn usable(path: &Path) -> bool {
    playlist::is_video(path) || path.is_dir()
}

fn first_file(data: &IDataObject) -> Option<PathBuf> {
    unsafe {
        let mut medium = data.GetData(&FILES).ok()?;
        let drop = HDROP(medium.u.hGlobal.0);
        let mut name = vec![0u16; DragQueryFileW(drop, 0, None) as usize + 1];
        let length = DragQueryFileW(drop, 0, Some(&mut name)) as usize;
        ReleaseStgMedium(&mut medium);
        name.get(..length)
            .filter(|name| !name.is_empty())
            .map(|name| OsString::from_wide(name).into())
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFindLastID, ILFree, SHCreateDataObject};
    use windows::core::HSTRING;

    use super::*;

    #[test]
    fn shell_drop_data_has_the_path_for_files_and_folders() {
        unsafe {
            OleInitialize(None).unwrap();
            let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
            for path in [
                crate_dir.join("sundown-settings.manifest"),
                crate_dir.into(),
            ] {
                let folder = ILCreateFromPathW(&HSTRING::from(path.parent().unwrap()));
                let item = ILCreateFromPathW(&HSTRING::from(path.as_path()));
                assert!(!folder.is_null() && !item.is_null());
                let data = SHCreateDataObject::<_, IDataObject>(
                    Some(folder),
                    Some(&[ILFindLastID(item)]),
                    None::<&IDataObject>,
                );
                ILFree(Some(item));
                ILFree(Some(folder));
                assert_eq!(first_file(&data.unwrap()).as_deref(), Some(path.as_path()));
            }
            OleUninitialize();
        }
    }
}
