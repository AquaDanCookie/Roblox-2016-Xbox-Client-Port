//! Windows calls the rest of the shell needs, behind safe functions.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE, LocalFree, MAX_PATH,
};
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MessageBoxW, SW_SHOWNORMAL,
};

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

fn from_wide(text: &[u16]) -> OsString {
    let end = text
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(text.len());
    OsString::from_wide(&text[..end])
}

fn has_std_handle(kind: STD_HANDLE) -> bool {
    // SAFETY: plain system call without pointers.
    let handle = unsafe { GetStdHandle(kind) };
    !handle.is_null() && handle != INVALID_HANDLE_VALUE
}

/// False when the app was started from Explorer, where nobody can read stderr.
pub fn stderr_is_visible() -> bool {
    has_std_handle(STD_ERROR_HANDLE)
}

/// Release builds are window programs, which Windows starts without a console
/// even from a terminal. Output that is already redirected stays redirected.
pub fn attach_parent_console() {
    let missing: Vec<STD_HANDLE> = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .into_iter()
        .filter(|kind| !has_std_handle(*kind))
        .collect();
    if missing.is_empty() {
        return;
    }
    // SAFETY: plain system call; it fails when the parent has no console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return;
    }
    for kind in missing {
        if has_std_handle(kind) {
            continue;
        }
        if let Ok(console) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            // SAFETY: the handle is leaked below, so it stays valid.
            unsafe { SetStdHandle(kind, console.as_raw_handle()) };
            std::mem::forget(console);
        }
    }
}

pub fn message_box(message: &str, error: bool) {
    let text = wide(message);
    let title = wide("Roblox 2016 Xbox");
    let icon = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    // SAFETY: both strings are null-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_SETFOREGROUND | icon,
        );
    }
}

/// Opens a folder, web page or registered protocol link with its handler.
/// The target goes to Windows as one value, never through a command line.
pub fn open(target: impl AsRef<OsStr>) -> io::Result<()> {
    let target = wide(target);
    // Handlers can be COM objects, and the window thread has its own COM mode.
    std::thread::spawn(move || {
        let verb = wide("open");
        // SAFETY: every pointer is valid or null for the whole call, and COM is
        // released on the thread that set it up.
        unsafe {
            let com = CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            );
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
            info.lpVerb = verb.as_ptr();
            info.lpFile = target.as_ptr();
            info.nShow = SW_SHOWNORMAL;
            let result = if ShellExecuteExW(&mut info) == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            };
            if com >= 0 {
                CoUninitialize();
            }
            result
        }
    })
    .join()
    .unwrap_or_else(|_| Err(io::Error::other("the Windows shell call failed")))
}

/// IDs and program names of the processes in this logon session.
pub fn processes() -> Vec<(u32, String)> {
    let session = |pid: u32| {
        let mut id = 0;
        // SAFETY: `id` is valid for the whole call.
        (unsafe { ProcessIdToSessionId(pid, &mut id) } != 0).then_some(id)
    };
    let own_session = session(std::process::id());
    let mut found = Vec::new();
    // SAFETY: the snapshot handle is owned and closed on return, and `entry`
    // carries the size the API asks for.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let snapshot = OwnedHandle::from_raw_handle(snapshot);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.as_raw_handle() as HANDLE, &mut entry);
        while more != 0 {
            if session(entry.th32ProcessID) == own_session {
                let name = from_wide(&entry.szExeFile).to_string_lossy().into_owned();
                found.push((entry.th32ProcessID, name));
            }
            more = Process32NextW(snapshot.as_raw_handle() as HANDLE, &mut entry);
        }
    }
    found
}

fn registry_string(root: HKEY, key: &str, name: Option<&str>) -> Option<OsString> {
    let key = wide(key);
    let name = name.map(wide);
    let name = name.as_ref().map_or(null(), |name| name.as_ptr());
    let mut buffer = vec![0u16; 4 * MAX_PATH as usize];
    let mut size = (buffer.len() * size_of::<u16>()) as u32;
    // SAFETY: `size` is the length of `buffer` in bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name,
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS)
        .then(|| from_wide(&buffer))
        .filter(|value| !value.is_empty())
}

/// The program registered for `scheme:` links, when it still exists.
pub fn protocol_handler(scheme: &str) -> Option<PathBuf> {
    let command = registry_string(
        HKEY_CLASSES_ROOT,
        &format!(r"{scheme}\shell\open\command"),
        None,
    )?;
    let program = command_program(command.to_str()?)?;
    program.is_file().then_some(program)
}

/// The program at the start of a registered command such as
/// `"C:\Roblox\RobloxPlayerBeta.exe" %1`.
fn command_program(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => {
            let end = command.to_ascii_lowercase().find(".exe")? + ".exe".len();
            &command[..end]
        }
    };
    (!program.is_empty()).then(|| PathBuf::from(program))
}

/// Where an installer registered `program`, for this user or for everyone.
pub fn app_path(program: &str) -> Option<PathBuf> {
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{program}");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|root| registry_string(root, &key, None))
        .map(|path| PathBuf::from(path.to_string_lossy().trim_matches('"')))
        .find(|path| path.is_file())
}

type CryptCall = unsafe fn(&CRYPT_INTEGER_BLOB, &mut CRYPT_INTEGER_BLOB) -> i32;

fn crypt(data: &[u8], call: CryptCall) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: `input` is only read. On success Windows allocates the output,
    // which is copied, wiped and freed here.
    unsafe {
        if call(&input, &mut output) == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = bytes.to_vec();
        bytes.fill(0);
        LocalFree(output.pbData.cast());
        Ok(copy)
    }
}

/// Encrypts `data` with a key only this Windows account can use.
pub fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
    crypt(data, |input, output| unsafe {
        CryptProtectData(
            input,
            null(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            output,
        )
    })
}

pub fn unprotect(data: &[u8]) -> io::Result<Vec<u8>> {
    crypt(data, |input, output| unsafe {
        CryptUnprotectData(
            input,
            null_mut(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            output,
        )
    })
}

pub fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_commands_name_their_program() {
        for command in [
            r#""C:\Program Files\Roblox\RobloxPlayerBeta.exe" %1"#,
            r"C:\Program Files\Roblox\RobloxPlayerBeta.exe %1",
        ] {
            assert_eq!(
                command_program(command),
                Some(PathBuf::from(
                    r"C:\Program Files\Roblox\RobloxPlayerBeta.exe"
                ))
            );
        }
        assert_eq!(command_program(""), None);
        assert_eq!(command_program(r#""""#), None);
    }

    #[test]
    fn protected_data_round_trips() {
        let secret = b"not a real session";
        let sealed = protect(secret).unwrap();
        assert!(!sealed.windows(secret.len()).any(|part| part == secret));
        assert_eq!(unprotect(&sealed).unwrap(), secret);
        assert!(unprotect(b"garbage").is_err());
    }

    #[test]
    fn the_process_list_contains_this_test() {
        assert!(
            processes()
                .iter()
                .any(|(pid, name)| *pid == std::process::id() && name.ends_with(".exe"))
        );
    }

    #[test]
    fn unknown_protocols_have_no_handler() {
        assert_eq!(protocol_handler("roblox-2016-xbox-missing"), None);
    }
}
