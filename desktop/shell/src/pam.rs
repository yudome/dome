use std::{ffi::{CStr, CString, c_char, c_int, c_void}, path::PathBuf, ptr};
use zeroize::Zeroize;

const SERVICE: &str = "dome-shell";
const RULES: &str = "auth required pam_unix.so\naccount required pam_unix.so\n";
const SUCCESS: c_int = 0;
const ABORT: c_int = 26;
const CONVERSATION: c_int = 19;
const HIDDEN: c_int = 1;
const SHOWN: c_int = 2;

#[repr(C)]
struct Message { style: c_int, text: *const c_char }

#[repr(C)]
struct Response { text: *mut c_char, code: c_int }

type Talk = extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conversation { talk: Talk, data: *mut c_void }

#[allow(unsafe_code)]
#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, talk: *const Conversation, handle: *mut *mut c_void) -> c_int;
    fn pam_start_confdir(service: *const c_char, user: *const c_char, talk: *const Conversation, folder: *const c_char, handle: *mut *mut c_void) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

#[allow(unsafe_code)]
extern "C" fn answer(count: c_int, messages: *mut *const Message, out: *mut *mut Response, data: *mut c_void) -> c_int {
    let Ok(count) = usize::try_from(count) else { return CONVERSATION };
    if !(1..=32).contains(&count) || messages.is_null() || out.is_null() || data.is_null() { return CONVERSATION }
    unsafe {
        let all: *mut Response = libc::calloc(count, size_of::<Response>()).cast();
        if all.is_null() { return CONVERSATION }
        for n in 0..count {
            if matches!((**messages.add(n)).style, HIDDEN | SHOWN) { (*all.add(n)).text = libc::strdup(data.cast()) }
        }
        *out = all;
    }
    SUCCESS
}

fn rules() -> Option<CString> {
    let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("dome-shell-pam");
    std::fs::create_dir_all(&folder).ok()?;
    let file = folder.join(SERVICE);
    if std::fs::read(&file).ok().as_deref() != Some(RULES.as_bytes()) { std::fs::write(&file, RULES).ok()? }
    CString::new(folder.into_os_string().into_encoded_bytes()).ok()
}

#[allow(unsafe_code)]
fn owner() -> Option<CString> {
    unsafe {
        let person = libc::getpwuid(libc::getuid());
        (!person.is_null()).then(|| CStr::from_ptr((*person).pw_name).to_owned())
    }
}

#[allow(unsafe_code)]
pub fn check(word: &str) -> Result<bool, String> {
    let user = owner().ok_or("this user has no name")?;
    let Ok(word) = CString::new(word) else { return Ok(false) };
    let talk = Conversation { talk: answer, data: word.as_ptr().cast_mut().cast() };
    let mut handle = ptr::null_mut();
    let started = unsafe {
        match rules() {
            Some(folder) => pam_start_confdir(c"dome-shell".as_ptr(), user.as_ptr(), &talk, folder.as_ptr(), &mut handle),
            None => pam_start(c"login".as_ptr(), user.as_ptr(), &talk, &mut handle),
        }
    };
    if started != SUCCESS || handle.is_null() { return Err(format!("PAM did not start: {started}")) }
    let mut status = unsafe { pam_authenticate(handle, 0) };
    if status == SUCCESS { status = unsafe { pam_acct_mgmt(handle, 0) } }
    unsafe { pam_end(handle, status) };
    word.into_bytes().zeroize();
    if status == ABORT { return Err("PAM gave up".into()) }
    Ok(status == SUCCESS)
}
