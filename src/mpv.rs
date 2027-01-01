//! The few libmpv calls we need, loaded from libmpv-2.dll at run time.
use std::ffi::{c_char, c_void, CString};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

#[repr(C)]
pub struct Event { pub id: i32, pub error: i32, pub user: u64, pub data: *mut c_void }
#[repr(C)]
pub struct Property { pub name: *const c_char, pub format: i32, pub data: *mut c_void }
pub const FLAG: i32 = 3;
pub const INT64: i32 = 4;
pub const DOUBLE: i32 = 5;

type Ctx = *mut c_void;
pub struct Mpv {
    ctx: usize,
    option: unsafe extern "C" fn(Ctx, *const c_char, *const c_char) -> i32,
    command: unsafe extern "C" fn(Ctx, u64, *const *const c_char) -> i32,
    observe: unsafe extern "C" fn(Ctx, u64, *const c_char, i32) -> i32,
    wait: unsafe extern "C" fn(Ctx, f64) -> *const Event,
    wakeup: unsafe extern "C" fn(Ctx, extern "C" fn(*mut c_void), *mut c_void),
    init: unsafe extern "C" fn(Ctx) -> i32,
}

impl Mpv {
    pub unsafe fn load() -> Option<Mpv> {
        let name: Vec<u16> = "libmpv-2.dll\0".encode_utf16().collect();
        let lib = LoadLibraryW(name.as_ptr());
        if lib.is_null() { return None; }
        macro_rules! f {
            ($n:literal) => { std::mem::transmute(GetProcAddress(lib, concat!($n, "\0").as_ptr())?) };
        }
        let create: unsafe extern "C" fn() -> Ctx = f!("mpv_create");
        let m = Mpv {
            ctx: create() as usize,
            option: f!("mpv_set_option_string"),
            command: f!("mpv_command_async"),
            observe: f!("mpv_observe_property"),
            wait: f!("mpv_wait_event"),
            wakeup: f!("mpv_set_wakeup_callback"),
            init: f!("mpv_initialize"),
        };
        (m.ctx != 0).then_some(m)
    }
    fn ctx(&self) -> Ctx { self.ctx as Ctx }
    pub fn option(&self, name: &str, value: &str) {
        let (n, v) = (CString::new(name).unwrap(), CString::new(value).unwrap());
        unsafe { (self.option)(self.ctx(), n.as_ptr(), v.as_ptr()) };
    }
    pub fn start(&self, cb: extern "C" fn(*mut c_void), data: *mut c_void) -> bool {
        unsafe {
            if (self.init)(self.ctx()) < 0 { return false; }
            (self.wakeup)(self.ctx(), cb, data);
        }
        true
    }
    /// Always asynchronous, so the UI thread never blocks on the video thread.
    pub fn command(&self, args: &[&str]) {
        let owned: Vec<CString> = args.iter().filter_map(|a| CString::new(*a).ok()).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.command)(self.ctx(), 0, ptrs.as_ptr()) };
    }
    pub fn observe(&self, id: u64, name: &str, format: i32) {
        let n = CString::new(name).unwrap();
        unsafe { (self.observe)(self.ctx(), id, n.as_ptr(), format) };
    }
    pub unsafe fn next_event(&self) -> &Event { &*(self.wait)(self.ctx(), 0.0) }
}
