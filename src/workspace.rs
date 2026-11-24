use crate::paths::DEFAULT_ROOT;
use std::path::{Path, PathBuf};
use windows::{
    core::{implement, w, Error, Interface, Ref, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::{Com::*, Ole::IOleWindow},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

#[implement(IFileDialogEvents)]
struct PickerTheme;

fn picker_window(dialog: Ref<IFileDialog>) -> Option<super::H> {
    let ole = dialog.as_ref()?.cast::<IOleWindow>().ok()?;
    let handle = unsafe { ole.GetWindow().ok()? };
    Some(handle.0 as super::H)
}

unsafe extern "system" fn picker_theme_proc(
    window: super::H,
    message: u32,
    w: usize,
    l: isize,
    subclass: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass},
        WindowsAndMessaging::{WM_NCDESTROY, WM_SETTINGCHANGE, WM_THEMECHANGED},
    };
    if matches!(message, WM_SETTINGCHANGE | WM_THEMECHANGED) {
        crate::appearance::refresh_popup(window);
    } else if message == WM_NCDESTROY {
        RemoveWindowSubclass(window, Some(picker_theme_proc), subclass);
    }
    DefSubclassProc(window, message, w, l)
}

#[allow(non_snake_case)]
impl IFileDialogEvents_Impl for PickerTheme_Impl {
    fn OnFolderChange(&self, dialog: Ref<IFileDialog>) -> Result<()> {
        if let Some(window) = picker_window(dialog) {
            unsafe {
                crate::appearance::popup_chrome(window);
                windows_sys::Win32::UI::Shell::SetWindowSubclass(
                    window,
                    Some(picker_theme_proc),
                    1,
                    0,
                );
            }
        }
        Ok(())
    }

    fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnOverwrite(
        &self,
        dialog: Ref<IFileDialog>,
        item: Ref<IShellItem>,
    ) -> Result<FDE_OVERWRITE_RESPONSE> {
        let Some(window) = picker_window(dialog) else {
            return Ok(FDEOR_DEFAULT);
        };
        let Some(path) = item.as_ref().and_then(|item| unsafe { path_of(item).ok() }) else {
            return Ok(FDEOR_DEFAULT);
        };
        let replace = crate::form::confirm_with_title(
            window,
            "Confirm Save As",
            &format!("This file already exists. Replace it?\r\n\r\n{path}"),
            "Replace",
        );
        Ok(if replace { FDEOR_ACCEPT } else { FDEOR_REFUSE })
    }
}

unsafe fn show_picker(picker: &IFileDialog, owner: super::H) -> Result<()> {
    let events: IFileDialogEvents = PickerTheme.into();
    let subscription = picker.Advise(&events).ok();
    let result = picker.Show(Some(HWND(owner as *mut _)));
    if let Some(cookie) = subscription {
        let _ = picker.Unadvise(cookie);
    }
    result
}

/// Run the Explorer folder picker on the parent window's UI thread.
pub fn pick(owner: super::H, current: &str, title: &str) -> Result<Option<String>> {
    Ok(select(owner, current, title, FOS_PICKFOLDERS, &[])?.pop())
}

pub fn pick_files(owner: super::H) -> Result<Vec<String>> {
    select(
        owner,
        "",
        "Attach files",
        FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT,
        &[],
    )
}

pub fn pick_images(owner: super::H, current_image: &str) -> Result<Option<String>> {
    let current = Path::new(current_image)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("");
    let filters = [COMDLG_FILTERSPEC {
        pszName: w!("Images (PNG, JPG, BMP)"),
        pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp"),
    }];
    Ok(select(
        owner,
        current,
        "Choose background image",
        FOS_FILEMUSTEXIST,
        &filters,
    )?
    .pop())
}

const THEME_FILTER: [COMDLG_FILTERSPEC; 1] = [COMDLG_FILTERSPEC {
    pszName: w!("Codex Lite theme (*.json)"),
    pszSpec: w!("*.json"),
}];

pub fn pick_theme(owner: super::H) -> Result<Option<String>> {
    Ok(select(
        owner,
        "",
        "Import Codex Lite theme",
        FOS_FILEMUSTEXIST,
        &THEME_FILTER,
    )?
    .pop())
}

pub fn save_theme(owner: super::H) -> Result<Option<String>> {
    save(
        owner,
        "Export Codex Lite theme",
        "Codex-Lite-Theme.json",
        &THEME_FILTER,
        w!("json"),
    )
}

pub fn save_download(owner: super::H, name: &str) -> Result<Option<String>> {
    save(owner, "Save link as", name, &[], PCWSTR::null())
}

pub fn save_code(owner: super::H, language: &str) -> Result<Option<String>> {
    let language = language.to_ascii_lowercase();
    let extension = match language.as_str() {
        "rust" | "rs" => "rs",
        "python" | "py" => "py",
        "javascript" | "js" => "js",
        "typescript" | "ts" => "ts",
        "shell" | "bash" | "sh" | "zsh" => "sh",
        "powershell" | "ps1" => "ps1",
        "c++" | "cpp" => "cpp",
        "c#" | "csharp" => "cs",
        "c" | "css" | "go" | "html" | "java" | "json" | "lua" | "sql" | "toml" | "xml" | "yaml" => {
            language.as_str()
        }
        _ => "txt",
    };
    let extension_value = HSTRING::from(extension);
    save(
        owner,
        "Save code snippet",
        &format!("snippet.{extension}"),
        &[],
        PCWSTR(extension_value.as_ptr()),
    )
}

fn save(
    owner: super::H,
    title: &str,
    name: &str,
    filters: &[COMDLG_FILTERSPEC],
    extension: PCWSTR,
) -> Result<Option<String>> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let picker: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            picker.SetOptions(
                picker.GetOptions()?
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_OVERWRITEPROMPT,
            )?;
            picker.SetTitle(&HSTRING::from(title))?;
            if !extension.is_null() {
                picker.SetDefaultExtension(extension)?;
            }
            picker.SetFileName(&HSTRING::from(name))?;
            if !filters.is_empty() {
                picker.SetFileTypes(filters)?;
            }
            let data = crate::paths::data_dir().unwrap_or_else(|_| PathBuf::from(DEFAULT_ROOT));
            let folder: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(data.as_os_str()), None)?;
            picker.SetFolder(&folder)?;
            if let Err(error) = show_picker(&picker, owner) {
                if error.code().0 as u32 == 0x800704c7 {
                    return Ok(None);
                }
                return Err(error);
            }
            Ok(Some(path_of(&picker.GetResult()?)?))
        })();
        CoUninitialize();
        result
    }
}

fn select(
    owner: super::H,
    current: &str,
    title: &str,
    flags: FILEOPENDIALOGOPTIONS,
    filters: &[COMDLG_FILTERSPEC],
) -> Result<Vec<String>> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let picker: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            picker.SetOptions(
                picker.GetOptions()?
                    | flags
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR,
            )?;
            picker.SetTitle(&HSTRING::from(title))?;
            if flags & FOS_PICKFOLDERS != FILEOPENDIALOGOPTIONS(0) {
                picker.SetOkButtonLabel(w!("Select folder"))?;
            }
            if !filters.is_empty() {
                picker.SetFileTypes(filters)?;
            }
            let data = crate::paths::data_dir().unwrap_or_else(|_| PathBuf::from(DEFAULT_ROOT));
            let start = start_folder(current, &data);
            let folder: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(start.to_string_lossy().as_ref()), None)
                    .or_else(|_| {
                        SHCreateItemFromParsingName(&HSTRING::from(data.as_os_str()), None)
                    })?;
            picker.SetFolder(&folder)?;
            if let Err(error) = show_picker(&picker, owner) {
                if error.code().0 as u32 == 0x800704c7 {
                    return Ok(Vec::new());
                }
                return Err(error);
            }
            if flags & FOS_ALLOWMULTISELECT == FILEOPENDIALOGOPTIONS(0) {
                return Ok(vec![path_of(&picker.GetResult()?)?]);
            }
            let items = picker.GetResults()?;
            (0..items.GetCount()?)
                .map(|i| path_of(&items.GetItemAt(i)?))
                .collect()
        })();
        CoUninitialize();
        result
    }
}

fn start_folder(current: &str, default: &Path) -> PathBuf {
    let path = Path::new(current);
    if path.is_absolute() && path.is_dir() {
        if let Ok(absolute) = std::path::absolute(path) {
            return absolute;
        }
    }
    default.to_owned()
}

unsafe fn path_of(item: &IShellItem) -> Result<String> {
    let path = item.GetDisplayName(SIGDN_FILESYSPATH)?;
    let value = path.to_string().map_err(Error::from);
    CoTaskMemFree(Some(path.0.cast()));
    value
}

#[cfg(test)]
#[test]
fn file_dialog_starts_in_codex_lite_unless_given_a_valid_folder() {
    let workspace = env!("CARGO_MANIFEST_DIR");
    let data = Path::new(DEFAULT_ROOT);
    assert_eq!(start_folder("", data), data);
    assert_eq!(start_folder("relative-folder", data), data);
    assert_eq!(start_folder(workspace, data), Path::new(workspace));
}
