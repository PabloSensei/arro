//! A picture of the main window of this program, for the screenshots a scenario takes.
//! The window draws itself into the picture, so another window over it does not spoil it
//! and the real screen is never read.

use std::io;

/// The pixels of a window, top row first, four bytes a pixel in the order red, green,
/// blue, alpha.
pub struct WindowPicture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The largest visible top-level window of this process: the main window, as the
/// tooltips and the popups are smaller.
#[cfg(windows)]
fn own_window() -> io::Result<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GetClientRect, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct Search {
        process: u32,
        best: HWND,
        area: i64,
    }

    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the `Search` the caller passes and keeps alive for the call.
        let search = unsafe { &mut *(data as *mut Search) };
        let mut process = 0;
        // SAFETY: `window` comes from EnumWindows and `process` is a valid out pointer.
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        // SAFETY: plain queries of a window handle EnumWindows gave.
        let shown = unsafe { IsWindowVisible(window) } != 0
            && unsafe { GetWindow(window, GW_OWNER) }.is_null();
        if process != search.process || !shown {
            return 1;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `rect` is a valid out pointer.
        if unsafe { GetClientRect(window, &mut rect) } == 0 {
            return 1;
        }
        let area = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
        if area > search.area {
            search.area = area;
            search.best = window;
        }
        1
    }

    let mut search = Search {
        // SAFETY: no arguments, no state.
        process: unsafe { GetCurrentProcessId() },
        best: std::ptr::null_mut(),
        area: 0,
    };
    // SAFETY: `visit` only reads the handles it is given and writes into `search`, which
    // outlives the call.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    if search.best.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "the program shows no window",
        ));
    }
    Ok(search.best)
}

/// Draws the main window of this process into a picture.
#[cfg(windows)]
pub fn capture_own_window() -> io::Result<WindowPicture> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

    /// `PW_RENDERFULLCONTENT`: the window draws what DirectX composes, not only GDI.
    const RENDER_FULL_CONTENT: PRINT_WINDOW_FLAGS = 2;
    /// `PW_CLIENTONLY`: the client area, without the frame the system draws.
    const CLIENT_ONLY: PRINT_WINDOW_FLAGS = 1;

    let window = own_window()?;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `window` is a live window of this process and `rect` a valid out pointer.
    unsafe { GetClientRect(window, &mut rect) };
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 {
        return Err(io::Error::other("the window has no area"));
    }

    // SAFETY: the device contexts and the bitmap are created, used and freed in this
    // block, each once; the buffer of GetDIBits has room for every row.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(memory, bitmap);
        let drawn = PrintWindow(window, memory, RENDER_FULL_CONTENT | CLIENT_ONLY) != 0;
        SelectObject(memory, old);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // A negative height asks for the top row first.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            bgra.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), screen);
        if !drawn || rows != height {
            return Err(io::Error::other(
                "the window could not be drawn into a picture",
            ));
        }
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok(WindowPicture {
            width: width as u32,
            height: height as u32,
            rgba: bgra,
        })
    }
}

/// Gives the main window of this process a client area of `width` by `height` pixels,
/// so the pictures of a scenario have one size on every run. A maximized window is
/// restored first.
#[cfg(windows)]
pub fn resize_own_window(width: u32, height: u32) -> io::Result<()> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
        SetWindowPos, ShowWindow,
    };

    let window = own_window()?;
    let empty = || RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let (mut outer, mut inner) = (empty(), empty());
    // SAFETY: `window` is a live window of this process and the rects valid out pointers.
    unsafe {
        ShowWindow(window, SW_RESTORE);
        GetWindowRect(window, &mut outer);
        GetClientRect(window, &mut inner);
    }
    let frame_width = (outer.right - outer.left) - (inner.right - inner.left);
    let frame_height = (outer.bottom - outer.top) - (inner.bottom - inner.top);
    let to_i32 = |value: u32| i32::try_from(value).map_err(|_| io::Error::other("too large"));
    // SAFETY: a plain call on a live window of this process.
    let moved = unsafe {
        SetWindowPos(
            window,
            std::ptr::null_mut(),
            0,
            0,
            to_i32(width)? + frame_width,
            to_i32(height)? + frame_height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    if moved == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Other systems take the screenshots of a scenario by other means.
#[cfg(not(windows))]
pub fn capture_own_window() -> io::Result<WindowPicture> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "window pictures are taken on Windows only",
    ))
}

/// Other systems keep the size of the window.
#[cfg(not(windows))]
pub fn resize_own_window(_width: u32, _height: u32) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "the window is sized by a scenario on Windows only",
    ))
}
