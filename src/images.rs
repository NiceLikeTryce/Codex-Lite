use super::*;
use std::{
    cell::{OnceCell, RefCell},
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf, Prefix},
    rc::{Rc, Weak},
    sync::OnceLock,
};
use windows::{core::Interface, Win32::System::Com::IStream};
use windows_sys::{
    core::GUID,
    Win32::{
        Graphics::GdiPlus::*,
        Security::Cryptography::{CryptStringToBinaryA, CRYPT_STRING_BASE64},
        System::{DataExchange::*, Memory::*},
        UI::Shell::SHCreateMemStream,
    },
};

const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 80_000_000;
const PNG_ENCODER: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
const PNG_HEADER: &[u8] = b"\x89PNG\r\n\x1a\n";
const ARGB: i32 = 0x0026_200a;
pub const PASTE: u32 = WM_APP + 97;
pub const COMPOSER_X_PAD: i32 = 3;
pub const COMPOSER_Y_PAD: i32 = 4;
pub const COMPOSER_REMOVE_WIDTH: i32 = 21;

pub struct Thumbnail {
    pub width: i32,
    pub height: i32,
    pixels: Vec<u8>,
}

impl Thumbnail {
    pub fn composer_tile_width(&self, max: i32, height: i32) -> i32 {
        let chrome = COMPOSER_X_PAD + COMPOSER_REMOVE_WIDTH;
        let (width, _) = fit(
            self.width,
            self.height,
            (max - chrome).max(1),
            (height - 2 * COMPOSER_Y_PAD).max(1),
        );
        width + chrome
    }

    pub fn info(&self) -> BITMAPINFO {
        BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.width,
                biHeight: self.height,
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB,
                biSizeImage: self.pixels.len() as u32,
                ..unsafe { zeroed() }
            },
            ..unsafe { zeroed() }
        }
    }

    pub unsafe fn draw(&self, dc: HDC, bounds: RECT) {
        let (w, h) = fit(
            self.width,
            self.height,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
        );
        let x = (bounds.left + bounds.right - w) / 2;
        let y = (bounds.top + bounds.bottom - h) / 2;
        let previous = SetStretchBltMode(dc, HALFTONE as i32);
        StretchDIBits(
            dc,
            x,
            y,
            w,
            h,
            0,
            0,
            self.width,
            self.height,
            self.pixels.as_ptr().cast(),
            &self.info(),
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        SetStretchBltMode(dc, previous);
    }
}

type Preview = Rc<Thumbnail>;

enum GeneratedSource {
    File(PathBuf),
    Encoded(String),
}

pub struct Generated {
    source: GeneratedSource,
    thumb: OnceCell<Option<Preview>>,
}

#[derive(Default)]
pub struct Gallery {
    pub pictures: Vec<(String, Rc<Generated>)>,
    pub selected: usize,
}

#[derive(Clone)]
pub enum Picture {
    Prompt(Preview),
    Generated {
        image: Rc<Generated>,
        size: (i32, i32),
        action: usize,
        primary: bool,
        selected: bool,
    },
}

impl Picture {
    pub fn size(&self) -> (i32, i32) {
        match self {
            Self::Prompt(image) => (image.width, image.height),
            Self::Generated { size, .. } => *size,
        }
    }
}

impl Generated {
    pub fn read(item: &Value) -> Option<Rc<Self>> {
        if strv(item, "status") != "completed" {
            return None;
        }
        let source = item["savedPath"]
            .as_str()
            .map(Path::new)
            .filter(|path| usable_file(path))
            .map(|path| GeneratedSource::File(path.to_owned()))
            .or_else(|| {
                let data = item["result"].as_str()?;
                (data.len() <= MAX_BYTES.div_ceil(3) * 4 + 64 && !data.is_empty())
                    .then(|| GeneratedSource::Encoded(data.to_owned()))
            })?;
        Some(Rc::new(Self {
            source,
            thumb: OnceCell::new(),
        }))
    }

    fn decode(&self, width: i32, height: i32) -> Option<Preview> {
        let render = |image| thumbnail_sized(image, width, height, 0xff28282c);
        unsafe {
            match &self.source {
                GeneratedSource::File(path) if usable_file(path) => with_file(path, render),
                GeneratedSource::File(_) => None,
                GeneratedSource::Encoded(data) => {
                    let bytes = if data.starts_with("data:") {
                        image_data(data)?
                    } else {
                        base64_image(data)?
                    };
                    with_data(&bytes, render)
                }
            }
        }
        .flatten()
        .map(Rc::new)
    }

    pub fn preview(self: &Rc<Self>, primary: bool) -> Option<Preview> {
        if !primary {
            return self.thumb.get_or_init(|| self.decode(92, 74)).clone();
        }
        GENERATED_PREVIEWS.with(|cache| {
            let mut cache = cache.borrow_mut();
            let this = Rc::downgrade(self);
            if let Some(position) = cache.iter().position(|(key, _)| key.ptr_eq(&this)) {
                let (key, preview) = cache.remove(position)?;
                cache.push_front((key, preview.clone()));
                return preview;
            }
            let preview = self.decode(768, 620);
            cache.push_front((this, preview.clone()));
            cache.truncate(3);
            preview
        })
    }

    pub fn viewer(&self) -> Option<Preview> {
        self.decode(1440, 1000)
    }
}

thread_local! {
    static PREVIEWS: RefCell<VecDeque<(PathBuf, Option<Preview>)>> = const { RefCell::new(VecDeque::new()) };
    static GENERATED_PREVIEWS: RefCell<VecDeque<(Weak<Generated>, Option<Preview>)>> = const { RefCell::new(VecDeque::new()) };
    static CHIPS: RefCell<HashMap<H, Preview>> = RefCell::new(HashMap::new());
}

pub fn set_chip(control: H, preview: Option<Preview>) -> bool {
    CHIPS.with(|chips| {
        let mut chips = chips.borrow_mut();
        let previous = chips.get(&control);
        if !matches!((previous, &preview), (None, None))
            && !previous
                .zip(preview.as_ref())
                .is_some_and(|(old, new)| Rc::ptr_eq(old, new))
        {
            if let Some(image) = preview {
                chips.insert(control, image);
            } else {
                chips.remove(&control);
            }
            unsafe {
                InvalidateRect(control, std::ptr::null(), 0);
            }
            true
        } else {
            false
        }
    })
}

pub fn chip(control: H) -> Option<Preview> {
    CHIPS.with(|chips| chips.borrow().get(&control).cloned())
}

pub fn is_image(item: &Value) -> bool {
    matches!(
        strv(item, "type"),
        "localImage" | "local_image" | "image" | "input_image"
    )
}

pub fn preview(item: &Value) -> Option<Preview> {
    match strv(item, "type") {
        "localImage" | "local_image" => preview_file(Path::new(item["path"].as_str()?)),
        "image" | "input_image" => {
            let url = item["url"]
                .as_str()
                .or_else(|| item["image_url"].as_str())?;
            unsafe {
                with_data(&image_data(url)?, thumbnail)
                    .flatten()
                    .map(Rc::new)
            }
        }
        _ => None,
    }
}

fn local_file(path: &Path) -> bool {
    use std::path::Component;
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
        if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

fn usable_file(path: &Path) -> bool {
    local_file(path)
        && path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES as u64)
}

fn preview_file(path: &Path) -> Option<Preview> {
    if !local_file(path) {
        return None;
    }
    PREVIEWS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache.iter().position(|(known, _)| known == path) {
            let entry = cache.remove(index).unwrap();
            let result = entry.1.clone();
            cache.push_front(entry);
            return result;
        }
        let result = usable_file(path)
            .then(|| unsafe { with_file(path, thumbnail).flatten().map(Rc::new) })
            .flatten();
        cache.push_front((path.to_path_buf(), result.clone()));
        cache.truncate(48);
        result
    })
}

fn fit(width: i32, height: i32, max_width: i32, max_height: i32) -> (i32, i32) {
    let scale = (f64::from(max_width) / f64::from(width))
        .min(f64::from(max_height) / f64::from(height))
        .min(1.0);
    (
        (f64::from(width) * scale).round().max(1.0) as i32,
        (f64::from(height) * scale).round().max(1.0) as i32,
    )
}

unsafe fn ready() -> bool {
    static STARTED: OnceLock<Option<usize>> = OnceLock::new();
    STARTED
        .get_or_init(|| {
            let mut options: GdiplusStartupInput = zeroed();
            options.GdiplusVersion = 1;
            options.SuppressExternalCodecs = 1;
            let mut token = 0;
            (GdiplusStartup(&mut token, &options, std::ptr::null_mut()) == 0).then_some(token)
        })
        .is_some()
}

unsafe fn with_file<T>(file: &Path, use_image: impl FnOnce(*mut GpImage) -> T) -> Option<T> {
    use std::os::windows::ffi::OsStrExt;
    if !ready() {
        return None;
    }
    let filename: Vec<_> = file.as_os_str().encode_wide().chain([0]).collect();
    let mut image = std::ptr::null_mut();
    if GdipLoadImageFromFile(filename.as_ptr(), &mut image) != 0 {
        return None;
    }
    let result = use_image(image);
    GdipDisposeImage(image);
    Some(result)
}

unsafe fn with_data<T>(data: &[u8], use_image: impl FnOnce(*mut GpImage) -> T) -> Option<T> {
    if !ready() || data.is_empty() || data.len() > MAX_BYTES {
        return None;
    }
    let stream = SHCreateMemStream(data.as_ptr(), data.len() as u32);
    if stream.is_null() {
        return None;
    }
    let stream = IStream::from_raw(stream);
    let mut image = std::ptr::null_mut();
    if GdipLoadImageFromStream(stream.as_raw(), &mut image) != 0 {
        return None;
    }
    let result = use_image(image);
    GdipDisposeImage(image);
    Some(result)
}

unsafe fn dimensions(image: *mut GpImage) -> Option<(i32, i32)> {
    let (mut width, mut height) = (0, 0);
    if GdipGetImageWidth(image, &mut width) != 0
        || GdipGetImageHeight(image, &mut height) != 0
        || width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return None;
    }
    Some((width as i32, height as i32))
}

fn thumbnail(image: *mut GpImage) -> Option<Thumbnail> {
    thumbnail_sized(image, 132, 88, 0xffeeeeee)
}

fn thumbnail_sized(
    image: *mut GpImage,
    max_width: i32,
    max_height: i32,
    background: u32,
) -> Option<Thumbnail> {
    unsafe {
        let (width, height) = dimensions(image)?;
        let (width, height) = fit(width, height, max_width, max_height);
        let mut rgba = vec![0u8; (width * height * 4) as usize];
        let mut bitmap = std::ptr::null_mut();
        if GdipCreateBitmapFromScan0(
            width,
            height,
            width * 4,
            ARGB,
            rgba.as_mut_ptr(),
            &mut bitmap,
        ) != 0
        {
            return None;
        }
        let mut graphics = std::ptr::null_mut();
        let drawn = if GdipGetImageGraphicsContext(bitmap.cast(), &mut graphics) == 0 {
            GdipGraphicsClear(graphics, background);
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            let code = GdipDrawImageRectI(graphics, image, 0, 0, width, height);
            GdipDeleteGraphics(graphics);
            code == 0
        } else {
            false
        };
        GdipDisposeImage(bitmap.cast());
        if !drawn {
            return None;
        }
        let stride = ((width as usize * 3) + 3) & !3;
        let mut pixels = vec![0; stride * height as usize];
        for (from, to) in rgba
            .chunks_exact(width as usize * 4)
            .rev()
            .zip(pixels.chunks_exact_mut(stride))
        {
            for (a, b) in from.chunks_exact(4).zip(to.chunks_exact_mut(3)) {
                b.copy_from_slice(&a[..3]);
            }
        }
        Some(Thumbnail {
            width,
            height,
            pixels,
        })
    }
}

fn image_data(url: &str) -> Option<Vec<u8>> {
    let (header, data) = url.split_once(',')?;
    if !matches!(
        header,
        "data:image/png;base64"
            | "data:image/jpeg;base64"
            | "data:image/webp;base64"
            | "data:image/gif;base64"
    ) {
        return None;
    }
    base64_image(data)
}

fn base64_image(data: &str) -> Option<Vec<u8>> {
    if data.is_empty() || data.len() > MAX_BYTES.div_ceil(3) * 4 {
        return None;
    }
    unsafe {
        let mut bytes = vec![0; data.len().div_ceil(4) * 3];
        let mut written = bytes.len() as u32;
        if CryptStringToBinaryA(
            data.as_ptr(),
            data.len() as u32,
            CRYPT_STRING_BASE64,
            bytes.as_mut_ptr(),
            &mut written,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0
        {
            return None;
        }
        bytes.truncate(written as usize);
        Some(bytes)
    }
}

enum ClipboardImage {
    Png(Vec<u8>),
    Bitmap(HBITMAP),
}

unsafe fn clipboard_image(owner: H) -> Option<ClipboardImage> {
    if OpenClipboard(owner) == 0 {
        return None;
    }
    let png = ["PNG", "image/png"].into_iter().find_map(|format| {
        let png_type = RegisterClipboardFormatW(wide(format).as_ptr());
        let handle = GetClipboardData(png_type) as *mut std::ffi::c_void;
        if handle.is_null() {
            return None;
        }
        let length = GlobalSize(handle);
        if !(PNG_HEADER.len()..=MAX_BYTES).contains(&length) {
            return None;
        }
        let data = GlobalLock(handle);
        if data.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(data.cast(), length);
        let result = bytes
            .starts_with(PNG_HEADER)
            .then(|| ClipboardImage::Png(bytes.to_vec()));
        GlobalUnlock(handle);
        result
    });
    let result = png.or_else(|| {
        let bitmap = GetClipboardData(2); // CF_BITMAP, synthesized by Windows for DIB/DIBV5.
        if bitmap == 0 {
            return None;
        }
        let mut info: BITMAP = zeroed();
        if GetObjectW(
            bitmap,
            size_of::<BITMAP>() as i32,
            (&mut info as *mut BITMAP).cast(),
        ) == 0
            || u64::from(info.bmWidth.unsigned_abs()) * u64::from(info.bmHeight.unsigned_abs())
                > MAX_PIXELS
        {
            return None;
        }
        let copy = CopyImage(bitmap, IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION);
        (copy != 0).then_some(ClipboardImage::Bitmap(copy))
    });
    CloseClipboard();
    result
}

fn save_clipboard_image(image: ClipboardImage) -> io::Result<PathBuf> {
    let save = |image| {
        let folder = paths::data_dir()?.join("attachments").join("clipboard");
        fs::create_dir_all(&folder)?;
        let nonce =
            unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
        let path = folder.join(format!("image-{nonce:?}.png"));
        match image {
            ClipboardImage::Png(bytes) => {
                if unsafe { with_data(&bytes, |image| dimensions(image)) }
                    .flatten()
                    .is_none()
                {
                    return Err(io::Error::other("Invalid clipboard image."));
                }
                fs::write(&path, bytes)?;
            }
            ClipboardImage::Bitmap(handle) => unsafe {
                use std::os::windows::ffi::OsStrExt;
                let mut bitmap = std::ptr::null_mut();
                if !ready() || GdipCreateBitmapFromHBITMAP(handle, 0, &mut bitmap) != 0 {
                    return Err(io::Error::other("Could not decode the clipboard image."));
                }
                let filename: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
                let status = GdipSaveImageToFile(
                    bitmap.cast(),
                    filename.as_ptr(),
                    &PNG_ENCODER,
                    std::ptr::null(),
                );
                GdipDisposeImage(bitmap.cast());
                if status != 0 {
                    let _ = fs::remove_file(&path);
                    return Err(io::Error::other("Could not save the clipboard image."));
                }
            },
        }
        std::result::Result::Ok(path)
    };
    let handle = match &image {
        ClipboardImage::Bitmap(handle) => *handle,
        _ => 0,
    };
    let result = save(image);
    if handle != 0 {
        unsafe {
            DeleteObject(handle);
        }
    }
    result
}

pub unsafe fn paste(edit: H) -> Option<io::Result<PathBuf>> {
    clipboard_image(edit).map(save_clipboard_image)
}

#[cfg(test)]
pub unsafe fn test_clipboard_bitmap() -> PathBuf {
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = 80;
    info.bmiHeader.biHeight = -54;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    let bitmap = CreateDIBSection(0, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
    assert_ne!(bitmap, 0);
    std::slice::from_raw_parts_mut(bits.cast::<u32>(), 80 * 54).fill(0x00d92312);
    save_clipboard_image(ClipboardImage::Bitmap(bitmap)).unwrap()
}

#[cfg(test)]
#[test]
fn png_clipboard_bytes_are_preserved() {
    let bitmap_path = unsafe { test_clipboard_bitmap() };
    let bytes = fs::read(&bitmap_path).unwrap();
    let pasted_path = save_clipboard_image(ClipboardImage::Png(bytes.clone())).unwrap();
    assert_eq!(fs::read(&pasted_path).unwrap(), bytes);
    let image = preview_file(&pasted_path).unwrap();
    assert_eq!((image.width, image.height), (80, 54));
    fs::remove_file(bitmap_path).unwrap();
    fs::remove_file(pasted_path).unwrap();
}
