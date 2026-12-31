//! Direct calls into Windows: the built-in console host (for the terminal)
//! and title bar colors. Hand-written so no library is needed.

#[cfg(windows)]
#[allow(non_snake_case, clippy::upper_case_acronyms)]
mod imp {
    use std::{
        sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering::Relaxed},
        ffi::c_void,
        fs::File,
        io,
        mem::{size_of, zeroed},
        os::windows::{ffi::OsStrExt, io::FromRawHandle},
        path::Path,
        ptr::{null, null_mut},
    };

    #[repr(C)]
    struct GUID(u32, u16, u16, [u8; 8]);
    #[repr(C)]
    struct SHFILEOPSTRUCTW {
        window: HANDLE,
        what: u32,
        from: *const u16,
        to: *const u16,
        flags: u16,
        aborted: BOOL,
        names: *mut c_void,
        title: *const u16,
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, how: u32) -> i32;
        fn CoCreateInstance(class: *const GUID, outer: *mut c_void, context: u32, iid: *const GUID, out: *mut *mut c_void) -> i32;
        fn CoTaskMemFree(p: *mut c_void);
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHFileOperationW(op: *mut SHFILEOPSTRUCTW) -> i32;
        fn SHAppBarMessage(message: u32, bar: *mut APPBARDATA) -> usize;
    }
    #[repr(C)]
    struct APPBARDATA {
        size: u32,
        window: HANDLE,
        message: u32,
        edge: u32,
        place: RECT,
        value: isize,
    }

    /// Entry `n` of a COM object's table.
    ///
    /// # Safety
    /// `p` must be such an object and `F` the type of that entry.
    unsafe fn entry<F: Copy>(p: *mut c_void, n: usize) -> F {
        // SAFETY: see above; a function pointer is as wide as an entry.
        unsafe { std::mem::transmute_copy(&*(*p.cast::<*const *const c_void>()).add(n)) }
    }

    /// Windows' own window for picking a folder. Waits, so not for the thread
    /// that draws.
    pub fn pick_folder() -> Option<std::path::PathBuf> {
        pick(0x860)
    }
    pub fn pick_file() -> Option<std::path::PathBuf> {
        pick(0x1840)
    }

    fn pick(options: u32) -> Option<std::path::PathBuf> {
        const DIALOG: GUID = GUID(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
        const OPEN: GUID = GUID(0xD57C7288, 0xD4AD, 0x4768, [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60]);
        type Get = extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
        type Release = extern "system" fn(*mut c_void) -> u32;
        // SAFETY: entries of IFileOpenDialog: 2 Release, 3 Show, 9 SetOptions,
        // 20 GetResult. Entry 5 of the item gives its path, freed below.
        // 0x20 = folders, 0x40 = only ones on disk, 0x800 = they must exist,
        // 0x1000 = so must files.
        unsafe {
            CoInitializeEx(null_mut(), 2);
            let (mut d, mut item, mut name) = (null_mut(), null_mut(), null_mut::<u16>());
            if CoCreateInstance(&DIALOG, null_mut(), 1, &OPEN, &mut d) < 0 {
                return None;
            }
            entry::<extern "system" fn(*mut c_void, u32) -> i32>(d, 9)(d, options);
            let mut found = None;
            if entry::<extern "system" fn(*mut c_void, HANDLE) -> i32>(d, 3)(d, null_mut()) >= 0 && entry::<Get>(d, 20)(d, &mut item) >= 0 {
                if entry::<extern "system" fn(*mut c_void, u32, *mut *mut u16) -> i32>(item, 5)(item, 0x8005_8000, &mut name) >= 0 {
                    let n = (0..).take_while(|i| *name.add(*i) != 0).count();
                    found = Some(String::from_utf16_lossy(std::slice::from_raw_parts(name, n)).into());
                    CoTaskMemFree(name.cast());
                }
                entry::<Release>(item, 2)(item);
            }
            entry::<Release>(d, 2)(d);
            found
        }
    }

    #[repr(C)]
    struct PROCESSENTRY32W {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        name: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(what: u32, pid: u32) -> HANDLE;
        fn Process32FirstW(h: HANDLE, e: *mut PROCESSENTRY32W) -> BOOL;
        fn Process32NextW(h: HANDLE, e: *mut PROCESSENTRY32W) -> BOOL;
        fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> BOOL;
    }

    /// The other programs of whoever is signed in, without Windows' services.
    pub fn programs() -> Vec<(u32, String)> {
        let session = |pid| {
            let mut s = u32::MAX;
            // SAFETY: a place for one number.
            unsafe { ProcessIdToSessionId(pid, &mut s) };
            s
        };
        let (own, mut v) = (std::process::id(), vec![]);
        // SAFETY: the entry knows its size, and the list is closed once.
        unsafe {
            let list = CreateToolhelp32Snapshot(2, 0);
            let mut e: PROCESSENTRY32W = zeroed();
            e.size = size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(list, &mut e);
            while more != 0 {
                if e.pid != own && session(e.pid) == session(own) {
                    let n = e.name.iter().position(|c| *c == 0).unwrap_or(0);
                    v.push((e.pid, String::from_utf16_lossy(&e.name[..n])));
                }
                more = Process32NextW(list, &mut e);
            }
            CloseHandle(list);
        }
        v
    }

    /// Moves a file or folder to the recycle bin.
    pub fn recycle(path: &Path) -> bool {
        // The list of names ends with an empty one.
        let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
        // 3 = delete. 0x4454 = to the bin, no questions unless it would be
        // gone for good, no messages.
        let mut op = SHFILEOPSTRUCTW { window: null_mut(), what: 3, from: from.as_ptr(), to: null(), flags: 0x4454, aborted: 0, names: null_mut(), title: null() };
        // SAFETY: the names outlive the call.
        unsafe { SHFileOperationW(&mut op) == 0 && op.aborted == 0 }
    }

    type HANDLE = *mut c_void;
    type BOOL = i32;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct COORD {
        X: i16,
        Y: i16,
    }

    #[repr(C)]
    struct STARTUPINFOW {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        numbers: [u32; 8],
        show: u16,
        cb2: u16,
        reserved2: *mut u8,
        handles: [HANDLE; 3],
    }
    #[repr(C)]
    struct STARTUPINFOEXW {
        info: STARTUPINFOW,
        attributes: *mut c_void,
    }
    #[repr(C)]
    struct PROCESS_INFORMATION {
        process: HANDLE,
        thread: HANDLE,
        pid: u32,
        tid: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(read: *mut HANDLE, write: *mut HANDLE, attributes: *const c_void, size: u32) -> BOOL;
        fn CreatePseudoConsole(size: COORD, input: HANDLE, output: HANDLE, flags: u32, out: *mut HANDLE) -> i32;
        fn ResizePseudoConsole(console: HANDLE, size: COORD) -> i32;
        fn ClosePseudoConsole(console: HANDLE);
        fn CloseHandle(h: HANDLE) -> BOOL;
        fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> BOOL;
        fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize, value: *const c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> BOOL;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(app: *const u16, command: *mut u16, pa: *const c_void, ta: *const c_void, inherit: BOOL, flags: u32, env: *const c_void, dir: *const u16, info: *const STARTUPINFOEXW, out: *mut PROCESS_INFORMATION) -> BOOL;
        fn GetCurrentThreadId() -> u32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumThreadWindows(thread: u32, f: extern "system" fn(HANDLE, isize) -> BOOL, value: isize) -> BOOL;
        fn SetPropW(window: HANDLE, name: *const u16, value: HANDLE) -> BOOL;
        fn RemovePropW(window: HANDLE, name: *const u16) -> HANDLE;
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default, PartialEq)]
    struct RECT {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    #[repr(C)]
    struct WINDOWPOS {
        window: HANDLE,
        after: HANDLE,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        flags: u32,
    }
    #[repr(C)]
    struct PLACE {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct TRACKMOUSEEVENT {
        size: u32,
        flags: u32,
        window: HANDLE,
        time: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ScreenToClient(window: HANDLE, p: *mut [i32; 2]) -> BOOL;
        fn GetClientRect(window: HANDLE, r: *mut RECT) -> BOOL;
        fn ShowWindow(window: HANDLE, how: i32) -> BOOL;
        fn InvalidateRect(window: HANDLE, r: *const RECT, erase: BOOL) -> BOOL;
        fn TrackMouseEvent(e: *mut TRACKMOUSEEVENT) -> BOOL;
        fn DragDetect(window: HANDLE, at: PLACE) -> BOOL;
        fn GetMessagePos() -> u32;
        fn GetWindowPlacement(window: HANDLE, p: *mut [i32; 11]) -> BOOL;
        fn SetWindowPlacement(window: HANDLE, p: *const [i32; 11]) -> BOOL;
        fn GetCursorPos(at: *mut [i32; 2]) -> BOOL;
        fn GetWindowRect(window: HANDLE, r: *mut RECT) -> BOOL;
        fn SendMessageW(window: HANDLE, message: u32, w: usize, l: isize) -> isize;
    }
    #[repr(C)]
    struct MONITORINFO {
        size: u32,
        area: RECT,
        work: RECT,
        flags: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsZoomed(window: HANDLE) -> BOOL;
        fn IsIconic(window: HANDLE) -> BOOL;
        fn IsWindowVisible(window: HANDLE) -> BOOL;
        fn FindWindowExW(parent: HANDLE, after: HANDLE, class: *const u16, title: *const u16) -> HANDLE;
        fn GetPropW(window: HANDLE, name: *const u16) -> HANDLE;
        fn GetWindowLongPtrW(window: HANDLE, what: i32) -> isize;
        fn SetWindowLongPtrW(window: HANDLE, what: i32, value: isize) -> isize;
        fn CallWindowProcW(old: HANDLE, window: HANDLE, message: u32, w: usize, l: isize) -> isize;
        fn DefWindowProcW(window: HANDLE, message: u32, w: usize, l: isize) -> isize;
        fn SetWindowPos(window: HANDLE, after: HANDLE, x: i32, y: i32, w: i32, h: i32, flags: u32) -> BOOL;
        fn MonitorFromRect(r: *const RECT, flags: u32) -> HANDLE;
        fn MonitorFromWindow(window: HANDLE, flags: u32) -> HANDLE;
        fn GetMonitorInfoW(monitor: HANDLE, info: *mut MONITORINFO) -> BOOL;
    }
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut c_void,
        size: usize,
    }
    // `debug` asks it for another function.
    #[allow(clashing_extern_declarations)]
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> HANDLE;
        fn GetProcAddress(module: HANDLE, name: *const u8) -> Option<unsafe extern "system" fn(HANDLE, *mut CompositionData) -> BOOL>;
    }
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(window: HANDLE, attribute: u32, value: *const c_void, size: u32) -> i32;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }
    fn size(cols: usize, rows: usize) -> COORD {
        COORD { X: cols.clamp(1, 1000) as i16, Y: rows.clamp(1, 1000) as i16 }
    }

    /// A shell running inside Windows' own pseudo console.
    pub struct Pty {
        console: HANDLE,
        process: HANDLE,
    }
    // SAFETY: these are plain kernel handles, usable from any thread.
    unsafe impl Send for Pty {}

    impl Pty {
        /// Returns the console plus the pipes to type into and read from.
        pub fn start(command: &str, dir: &Path, cols: usize, rows: usize) -> io::Result<(Self, File, File)> {
            // SAFETY: every pointer refers to a live local, sizes match the
            // declared structs, and handles are closed exactly once.
            unsafe {
                let (mut in_read, mut in_write, mut out_read, mut out_write) = (null_mut(), null_mut(), null_mut(), null_mut());
                if CreatePipe(&mut in_read, &mut in_write, null(), 0) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let input = File::from_raw_handle(in_write);
                if CreatePipe(&mut out_read, &mut out_write, null(), 0) == 0 {
                    let e = io::Error::last_os_error();
                    CloseHandle(in_read);
                    return Err(e);
                }
                let output = File::from_raw_handle(out_read);
                let mut console = null_mut();
                let hr = CreatePseudoConsole(size(cols, rows), in_read, out_write, 0, &mut console);
                // The console keeps its own copies of these two.
                CloseHandle(in_read);
                CloseHandle(out_write);
                if hr < 0 {
                    return Err(io::Error::from_raw_os_error(hr));
                }
                let mut pty = Self { console, process: null_mut() };

                let mut bytes = 0;
                InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
                let mut list = vec![0usize; bytes.div_ceil(size_of::<usize>())];
                let attributes = list.as_mut_ptr().cast::<c_void>();
                if InitializeProcThreadAttributeList(attributes, 1, 0, &mut bytes) == 0 {
                    return Err(io::Error::last_os_error());
                }
                const PSEUDOCONSOLE: usize = 0x0002_0016;
                let mut info: STARTUPINFOEXW = zeroed();
                info.info.cb = size_of::<STARTUPINFOEXW>() as u32;
                // Use the console's handles even if we were started with redirected ones.
                info.info.numbers[7] = 0x100;
                info.attributes = attributes;
                let mut made: PROCESS_INFORMATION = zeroed();
                let mut command = wide(command.as_ref());
                let dir = wide(dir.as_os_str());
                const EXTENDED_STARTUPINFO: u32 = 0x0008_0000;
                let ok = UpdateProcThreadAttribute(attributes, 0, PSEUDOCONSOLE, console, size_of::<HANDLE>(), null_mut(), null_mut()) != 0
                    && CreateProcessW(null(), command.as_mut_ptr(), null(), null(), 0, EXTENDED_STARTUPINFO, null(), dir.as_ptr(), &info, &mut made) != 0;
                let e = io::Error::last_os_error();
                DeleteProcThreadAttributeList(attributes);
                if !ok {
                    return Err(e);
                }
                CloseHandle(made.thread);
                pty.process = made.process;
                Ok((pty, input, output))
            }
        }

        pub fn resize(&self, cols: usize, rows: usize) {
            // SAFETY: the console handle is valid until drop.
            unsafe {
                ResizePseudoConsole(self.console, size(cols, rows));
            }
        }
    }

    impl Drop for Pty {
        fn drop(&mut self) {
            let (console, process) = (self.console as usize, self.process as usize);
            // Closing can wait for remaining output, so never do it on the UI thread.
            std::thread::spawn(move || {
                // SAFETY: we own both handles and nothing uses them after this.
                unsafe {
                    ClosePseudoConsole(console as HANDLE);
                    if process != 0 {
                        CloseHandle(process as HANDLE);
                    }
                }
            });
        }
    }

    extern "system" fn paint(window: HANDLE, value: isize) -> BOOL {
        // SAFETY: `value` points at the array in `title_bar`, which outlives the call.
        unsafe {
            for (attribute, color) in (*(value as *const [(u32, u32); 3])).iter() {
                DwmSetWindowAttribute(window, *attribute, (color as *const u32).cast(), 4);
            }
        }
        1
    }

    extern "system" fn blur_one(window: HANDLE, state: isize) -> BOOL {
        // A trace of colour is needed or Windows skips the strong blur.
        let mut policy = AccentPolicy { state: state as u32, flags: 0, color: 0x0100_0000, animation: 0 };
        let mut data = CompositionData { attribute: 19, data: (&raw mut policy).cast(), size: size_of::<AccentPolicy>() };
        // SAFETY: both structs live until the call returns.
        unsafe {
            // Not in the link library, so it is looked up by name.
            if let Some(set) = GetProcAddress(GetModuleHandleW(wide("user32.dll".as_ref()).as_ptr()), c"SetWindowCompositionAttribute".as_ptr().cast()) {
                set(window, &mut data);
            }
        }
        1
    }

    /// Blurs what shows through see-through parts of our windows.
    pub fn blur(b: master::Blur) {
        let state = match b {
            master::Blur::None => 0,
            master::Blur::Soft | master::Blur::Glass => 3,
            master::Blur::Strong => 4,
        };
        // SAFETY: only visits windows of this thread.
        unsafe {
            EnumThreadWindows(GetCurrentThreadId(), blur_one, state);
        }
    }

    /// The window's own procedure, kept with the window.
    const BEFORE: &str = "CodexBefore";

    /// The header we draw ourselves, in pixels: its height, then from and to of
    /// the empty part, which moves the window, and of the maximise button.
    static HEADER: [AtomicI32; 5] = [const { AtomicI32::new(0) }; 5];
    /// The mouse is on the maximise button. Windows keeps those messages to
    /// itself, because it shows its window layouts there.
    static ON_MAX: AtomicBool = AtomicBool::new(false);

    /// Where on the screen the left button went down in the header, or `NONE`,
    /// and whether it was on the header itself.
    static PRESS: AtomicIsize = AtomicIsize::new(NONE);
    static MAY_MOVE: AtomicBool = AtomicBool::new(false);
    const NONE: isize = isize::MIN;

    pub fn may_move(yes: bool) {
        MAY_MOVE.store(yes, Relaxed);
    }

    /// Whether it is snapped to a part of the screen. Not in the link library.
    fn arranged(w: HANDLE) -> bool {
        // SAFETY: looked up by name, and that is how it is declared.
        unsafe {
            let f = GetProcAddress(GetModuleHandleW(wide("user32.dll".as_ref()).as_ptr()), c"IsWindowArranged".as_ptr().cast());
            f.is_some_and(|f| std::mem::transmute::<_, extern "system" fn(HANDLE) -> i32>(f)(w) != 0)
        }
    }

    /// Lets Windows move the window until the button is let go, with snapping and
    /// all. Windows holds it where the mouse is by now, not at `from`, where it was
    /// pressed. So first the window goes to where that place is under the mouse. One
    /// that fills the screen or a half of it gets its own size back in the same
    /// step; left to Windows that comes later and is seen as a flicker.
    fn move_window(window: HANDLE, from: isize) {
        // SAFETY: own window. 0x112 with 0xF012 = move it by its title bar.
        unsafe {
            let (mut p, mut r) = ([0; 2], RECT::default());
            GetCursorPos(&mut p);
            GetWindowRect(window, &mut r);
            let (mut x, y) = (from as i16 as i32 - r.l, (from >> 16) as i16 as i32 - r.t);
            // Size, flags, how it is shown, two places, and the usual rectangle.
            let mut own = [44, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            if (IsZoomed(window) != 0 || arranged(window)) && GetWindowPlacement(window, &mut own) != 0 {
                let (all, wide, high) = (r.r - r.l, own[9] - own[7], own[10] - own[8]);
                // Buttons stay as far from their side of the window as they were.
                x = if x < wide / 2 { x } else if all - x < wide / 2 { wide - (all - x) } else { x * wide / all };
                // It counts from where the taskbar leaves room.
                let (dx, dy) = room(MonitorFromWindow(window, 2)).map_or((0, 0), |(k, a)| (k.l - a.l, k.t - a.t));
                (own[7], own[8]) = (p[0] - x - dx, p[1] - y - dy);
                (own[2], own[9], own[10]) = (1, own[7] + wide, own[8] + high);
                // 3 = without the animation.
                let still = |on: u32| DwmSetWindowAttribute(window, 3, (&raw const on).cast(), 4);
                still(1);
                SetWindowPlacement(window, &own);
                still(0);
            }
            // 0x15 = same size, same order, without taking the focus.
            SetWindowPos(window, null_mut(), p[0] - x, p[1] - y, 0, 0, 0x15);
            DefWindowProcW(window, 0x112, 0xF012, from);
        }
    }

    pub fn header(parts: [f32; 5]) {
        for (to, v) in HEADER.iter().zip(parts) {
            to.store(v.round() as i32, Relaxed);
        }
    }
    pub fn on_maximise() -> bool {
        ON_MAX.load(Relaxed)
    }

    /// Which part of the window a place in it is, as Windows numbers them.
    fn part([x, y]: [i32; 2], width: i32, zoomed: bool) -> isize {
        let [h, a, b, c, d] = [0, 1, 2, 3, 4].map(|n| HEADER[n].load(Relaxed));
        let edge = h / 6;
        match () {
            _ if y >= h => 1,
            // The top edge and its corners, to resize it.
            _ if y < edge && !zoomed => if x < edge * 2 { 13 } else if x >= width - edge * 2 { 14 } else { 12 },
            _ if (c..d).contains(&x) => 9,
            _ if (a..b).contains(&x) => 2,
            _ => 1,
        }
    }

    /// Whether Windows' taskbar slides in when the mouse is at the edge. Sanctum
    /// sets it to that as well, but then hides it.
    fn taskbar_slides() -> bool {
        let mut d = APPBARDATA { size: size_of::<APPBARDATA>() as u32, window: null_mut(), message: 0, edge: 0, place: RECT::default(), value: 0 };
        let class = wide("Shell_TrayWnd".as_ref());
        // SAFETY: plain queries with live arguments. 4 = how the taskbar is set.
        unsafe {
            let mut bar = null_mut();
            SHAppBarMessage(4, &mut d) & 1 != 0
                && loop {
                    bar = FindWindowExW(null_mut(), bar, class.as_ptr(), null());
                    if bar.is_null() || IsWindowVisible(bar) != 0 {
                        break !bar.is_null();
                    }
                }
        }
    }

    /// Windows pushes a maximised window with a title bar over the edges when it
    /// covers the whole screen. The thin border is a part of the title bar, so
    /// without it the window stays where it is. 0x800000 = that border.
    fn border(window: HANDLE, on: bool) {
        // SAFETY: own window. -16 = style.
        unsafe {
            let old = GetWindowLongPtrW(window, -16);
            let new = if on { old | 0x80_0000 } else { old & !0x80_0000 };
            if new != old {
                SetWindowLongPtrW(window, -16, new);
            }
        }
    }

    /// Where a maximised window goes, and its screen. A line stays free for a
    /// taskbar that slides in there.
    fn room(monitor: HANDLE) -> Option<(RECT, RECT)> {
        let mut m = MONITORINFO { size: size_of::<MONITORINFO>() as u32, area: RECT::default(), work: RECT::default(), flags: 0 };
        // SAFETY: fills in one struct.
        let ok = unsafe { GetMonitorInfoW(monitor, &mut m) } != 0;
        m.work.b -= (m.work == m.area && taskbar_slides()) as i32;
        ok.then_some((m.work, m.area))
    }

    /// Our window without Windows' title bar, but with its frame, so shadow,
    /// snapping and resizing stay. Windows also lets a maximised window hang
    /// over the screen's edges, and its blur fails there. This one fills the
    /// free screen exactly.
    extern "system" fn fitted(window: HANDLE, message: u32, w: usize, l: isize) -> isize {
        // SAFETY: `BEFORE` holds the procedure this one replaced, and `l`
        // points at the struct that belongs to each message.
        unsafe {
            let old = GetPropW(window, wide(BEFORE.as_ref()).as_ptr());
            let call = || if old.is_null() { DefWindowProcW(window, message, w, l) } else { CallWindowProcW(old, window, message, w, l) };
            match message {
                // Windows asks how large and where it is when maximised, as
                // second and third pair, seen from the screen's corner.
                0x24 => {
                    let result = call();
                    if let Some((k, a)) = room(MonitorFromWindow(window, 2)) {
                        let p = &mut *(l as *mut [[i32; 2]; 5]);
                        p[1] = [k.r - k.l, k.b - k.t];
                        p[2] = [k.l - a.l, k.t - a.t];
                    }
                    result
                }
                // Moves while maximised, to another screen for example.
                0x46 if IsZoomed(window) != 0 => {
                    border(window, false);
                    let result = call();
                    let p = &mut *(l as *mut WINDOWPOS);
                    let r = RECT { l: p.x, t: p.y, r: p.x + p.w, b: p.y + p.h };
                    // 1 and 2 = keeps its size, its place. Minimised is far outside.
                    if p.flags & 3 == 0 && p.x > -30000 && let Some((k, _)) = room(MonitorFromRect(&r, 2)) {
                        (p.x, p.y, p.w, p.h) = (k.l, k.t, k.r - k.l, k.b - k.t);
                    }
                    result
                }
                0x46 if IsIconic(window) == 0 => {
                    border(window, true);
                    call()
                }
                // How much of it is frame: nothing on top, and nothing at all
                // when maximised.
                0x83 if w != 0 => {
                    let r = l as *mut RECT;
                    let whole = *r;
                    let result = call();
                    (*r).t = whole.t;
                    if IsZoomed(window) != 0 {
                        *r = whole;
                    }
                    result
                }
                // What is under the mouse?
                0x84 => {
                    let result = call();
                    let (mut at, mut r) = ([l as i16 as i32, (l >> 16) as i16 as i32], RECT::default());
                    ScreenToClient(window, &mut at);
                    GetClientRect(window, &mut r);
                    if result == 1 { part(at, r.r, IsZoomed(window) != 0) } else { result }
                }
                0x201 => {
                    let high = (l >> 16) as i16 as i32;
                    PRESS.store(if high < HEADER[0].load(Relaxed) { GetMessagePos() as i32 as isize } else { NONE }, Relaxed);
                    MAY_MOVE.store(false, Relaxed);
                    call()
                }
                // A button of the header is dragged.
                0x200 if w & 1 != 0 && MAY_MOVE.load(Relaxed) && PRESS.load(Relaxed) != NONE => {
                    let (from, now) = (PRESS.load(Relaxed), GetMessagePos() as i32 as isize);
                    let far = [0, 16].iter().any(|n| ((from >> n) as i16 as i32 - (now >> n) as i16 as i32).abs() > HEADER[0].load(Relaxed) / 7);
                    if !far {
                        return call();
                    }
                    PRESS.store(NONE, Relaxed);
                    // For the program the mouse goes away and lets go there, so
                    // nothing is clicked or stays pressed.
                    let mut r = RECT::default();
                    GetClientRect(window, &mut r);
                    let away = (((r.b - 1) << 16) | (r.r / 2)) as isize;
                    for (m, w, l) in [(0x200, 1, away), (0x202, 0, away), (0x2A3, 0, 0)] {
                        SendMessageW(window, m, w, l);
                    }
                    move_window(window, from);
                    0
                }
                // The mouse moves over, or leaves, parts that Windows handles.
                0xA0 | 0x2A2 => {
                    let on = message == 0xA0 && w == 9;
                    if ON_MAX.swap(on, Relaxed) != on {
                        InvalidateRect(window, null(), 0);
                    }
                    if on {
                        TrackMouseEvent(&mut TRACKMOUSEEVENT { size: size_of::<TRACKMOUSEEVENT>() as u32, flags: 0x12, window, time: 0 });
                    }
                    call()
                }
                // The empty part or the maximise button is pressed: held and
                // moved it drags the window, like the rest of the header.
                // Passing it on would draw Windows' old button.
                0xA1 if w == 2 || w == 9 => {
                    if DragDetect(window, PLACE { x: l as i16 as i32, y: (l >> 16) as i16 as i32 }) != 0 {
                        move_window(window, l);
                        return 0;
                    }
                    if w == 9 {
                        ShowWindow(window, if IsZoomed(window) != 0 { 9 } else { 3 });
                    }
                    0
                }
                0xA3 if w == 9 => 0,
                0xA2 if w == 9 => 0,
                _ => call(),
            }
        }
    }

    extern "system" fn fit(window: HANDLE, _: isize) -> BOOL {
        let name = wide(BEFORE.as_ref());
        // SAFETY: a window of this thread. -4 = procedure, -16 = style,
        // 0x40000 = has a frame to size it with, 0x20 = look at the frame again.
        unsafe {
            if GetWindowLongPtrW(window, -16) & 0x40000 != 0 && GetPropW(window, name.as_ptr()).is_null() {
                SetPropW(window, name.as_ptr(), GetWindowLongPtrW(window, -4) as HANDLE);
                SetWindowLongPtrW(window, -4, fitted as *const () as isize);
                // A maximised one gets its place from `fitted`.
                SetWindowPos(window, null_mut(), 0, 0, 0, 0, 0x37);
                if IsZoomed(window) != 0 {
                    SetWindowPos(window, null_mut(), -8, -8, 99, 99, 0x34);
                }
            }
        }
        1
    }

    /// Takes Windows' title bar off, and makes maximised windows fit.
    pub fn own_header() {
        // SAFETY: only visits windows of this thread.
        unsafe {
            EnumThreadWindows(GetCurrentThreadId(), fit, 0);
        }
    }

    extern "system" fn find(window: HANDLE, to: isize) -> BOOL {
        // SAFETY: `to` is a live local of `main_window`. As in `fit`.
        unsafe {
            let ours = GetWindowLongPtrW(window, -16) & 0x40000 != 0;
            if ours {
                *(to as *mut HANDLE) = window;
            }
            !ours as BOOL
        }
    }

    fn main_window() -> Option<HANDLE> {
        let mut w: HANDLE = null_mut();
        // SAFETY: only visits windows of this thread, while `w` is alive.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), find, &raw mut w as isize) };
        (!w.is_null()).then_some(w)
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(what: i32) -> i32;
        fn CreateIconFromResourceEx(bits: *const u8, len: u32, icon: BOOL, version: u32, w: i32, h: i32, flags: u32) -> HANDLE;
        fn DestroyIcon(icon: HANDLE) -> BOOL;
    }

    /// Gives the window its icon, drawn for the sizes that Windows asks for.
    /// False if there is no window yet.
    pub fn icon(p: &crate::icon::Palette) -> bool {
        let Some(window) = main_window() else { return false };
        // The small one of the title and the large one of the taskbar.
        for (which, metric) in [(0, 49), (1, 11)] {
            // SAFETY: own window. The picture is only read during the call. The
            // icon from before was made here too, and nothing else has it.
            unsafe {
                let size = GetSystemMetrics(metric).clamp(16, 256);
                let bits = crate::icon::picture(p, size as usize);
                let new = CreateIconFromResourceEx(bits.as_ptr(), bits.len() as u32, 1, 0x30000, size, size, 0);
                if !new.is_null() {
                    let old = SendMessageW(window, 0x80, which, new as isize) as HANDLE;
                    if !old.is_null() {
                        DestroyIcon(old);
                    }
                }
            }
        }
        true
    }

    /// Where the window is on the screen, in pixels. For one that is maximised,
    /// where it goes when it no longer is.
    pub fn place() -> Option<crate::updates::Place> {
        let window = main_window()?;
        let (mut r, mut own) = (RECT::default(), [44, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // SAFETY: own window and live locals.
        unsafe {
            let (zoomed, small) = (IsZoomed(window) != 0, IsIconic(window) != 0);
            if !zoomed && !small {
                // Also right for one that is snapped to a side.
                return (GetWindowRect(window, &mut r) != 0).then_some(crate::updates::Place { sides: [r.l, r.t, r.r, r.b], maximised: false });
            }
            if GetWindowPlacement(window, &mut own) == 0 {
                return None;
            }
            // It counts from where the taskbar leaves room.
            let (dx, dy) = room(MonitorFromWindow(window, 2)).map_or((0, 0), |(k, a)| (k.l - a.l, k.t - a.t));
            // 2 = was maximised before it was minimised.
            Some(crate::updates::Place { sides: [own[7] + dx, own[8] + dy, own[9] + dx, own[10] + dy], maximised: zoomed || own[1] & 2 != 0 })
        }
    }

    /// Puts the window there, unless no screen shows that place.
    pub fn put(p: &crate::updates::Place) {
        let [l, t, r, b] = p.sides;
        let Some(window) = main_window() else { return };
        // SAFETY: own window. 0x14 = same order, without taking the focus.
        unsafe {
            if !MonitorFromRect(&RECT { l, t, r, b }, 0).is_null() {
                SetWindowPos(window, null_mut(), l, t, r - l, b - t, 0x14);
            }
        }
    }

    /// Tells the Sanctum shell not to give this window a border colour.
    extern "system" fn own_edge(window: HANDLE, on: isize) -> BOOL {
        let name = wide("SanctumOwnEdge".as_ref());
        // SAFETY: the name outlives the calls.
        unsafe {
            if on != 0 {
                SetPropW(window, name.as_ptr(), on as HANDLE);
            } else {
                RemovePropW(window, name.as_ptr());
            }
        }
        1
    }

    /// Colors as (red, green, blue). Windows 10 ignores this. Windows paints
    /// the border colour as a sheet behind see-through windows, so those get none.
    pub fn title_bar(back: [u8; 3], text: [u8; 3], border: [u8; 3], clear: bool) {
        let c = |c: [u8; 3]| u32::from_le_bytes([c[0], c[1], c[2], 0]);
        let set: [(u32, u32); 3] = [(35, c(back)), (36, c(text)), (34, if clear { 0xFFFF_FFFE } else { c(border) })];
        // SAFETY: only visits windows of this thread, while `set` is alive.
        unsafe {
            EnumThreadWindows(GetCurrentThreadId(), own_edge, clear as isize);
            EnumThreadWindows(GetCurrentThreadId(), paint, &raw const set as isize);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::{fs::File, io, path::Path};
    pub struct Pty;
    impl Pty {
        pub fn start(_: &str, _: &Path, _: usize, _: usize) -> io::Result<(Self, File, File)> {
            Err(io::Error::other("the built-in terminal only works on Windows so far"))
        }
        pub fn resize(&self, _: usize, _: usize) {}
    }
    pub fn pick_folder() -> Option<std::path::PathBuf> {
        None
    }
    pub fn pick_file() -> Option<std::path::PathBuf> {
        None
    }
    pub fn programs() -> Vec<(u32, String)> {
        vec![]
    }
    pub fn recycle(_: &Path) -> bool {
        false
    }
    pub fn title_bar(_: [u8; 3], _: [u8; 3], _: [u8; 3], _: bool) {}
    pub fn blur(_: master::Blur) {}
    pub fn own_header() {}
    pub fn icon(_: &crate::icon::Palette) -> bool {
        true
    }
    pub fn place() -> Option<crate::updates::Place> {
        None
    }
    pub fn put(_: &crate::updates::Place) {}
    pub fn may_move(_: bool) {}
    pub fn header(_: [f32; 5]) {}
    pub fn on_maximise() -> bool {
        false
    }
}

pub use imp::*;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn deleted_files_go_away() {
        let dir = std::env::temp_dir().join(format!("codex bin {}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("in/a.txt"), "x").unwrap();
        assert!(recycle(&dir) && !dir.exists());
        assert!(!recycle(&dir));
    }

    #[test]
    fn runs_a_real_shell() {
        let (pty, mut input, mut output) = Pty::start("cmd.exe /q", &std::env::temp_dir(), 80, 25).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = [0; 4096];
            while let Ok(n @ 1..) = output.read(&mut b) {
                let _ = tx.send(b[..n].to_vec());
            }
        });
        let mut screen = crate::vt::Screen::new(80, 25);
        input.write_all(b"set /a 6*7000\r").unwrap();
        let start = std::time::Instant::now();
        loop {
            if let Ok(b) = rx.recv_timeout(std::time::Duration::from_millis(100)) {
                screen.feed(&b);
                let reply = std::mem::take(&mut screen.reply);
                input.write_all(&reply).unwrap();
            }
            if screen.grid.iter().any(|r| r.iter().map(|c| c.c).collect::<String>().contains("42000")) {
                break;
            }
            assert!(start.elapsed().as_secs() < 20, "no answer from the shell");
        }
        pty.resize(100, 30);
    }
}
