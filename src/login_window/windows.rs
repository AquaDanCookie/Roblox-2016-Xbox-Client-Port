//! Browsers installed on Windows, each run in its own job object.

use std::ffi::{OsStr, OsString};
use std::io::{self, PipeReader, PipeWriter};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, STARTUPINFOEXW, UpdateProcThreadAttribute,
    WaitForSingleObject,
};

use super::{Engine, LOGIN_URL};
use crate::config::Paths;
use crate::windows::{app_path, env_dir, processes, wide};

/// Program names as registered under App Paths, with the usual install folder
/// for browsers that did not register one. Chromium comes first: its app mode
/// gives a plain window without tabs.
const BROWSERS: &[(Engine, &str, &str)] = &[
    (Engine::Chromium, "chrome.exe", r"Google\Chrome\Application"),
    (
        Engine::Chromium,
        "brave.exe",
        r"BraveSoftware\Brave-Browser\Application",
    ),
    (
        Engine::Chromium,
        "msedge.exe",
        r"Microsoft\Edge\Application",
    ),
    (Engine::Chromium, "vivaldi.exe", r"Vivaldi\Application"),
    (Engine::Firefox, "firefox.exe", "Mozilla Firefox"),
    (Engine::Firefox, "librewolf.exe", "LibreWolf"),
    (Engine::Firefox, "waterfox.exe", "Waterfox"),
    (Engine::Firefox, "floorp.exe", "Ablaze Floorp"),
    (Engine::Firefox, "zen.exe", "Zen Browser"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Browser {
    pub(super) engine: Engine,
    program: PathBuf,
}

impl Browser {
    pub(super) fn name(&self) -> String {
        self.program.display().to_string()
    }

    pub(super) fn profile_root(&self, paths: &Paths) -> PathBuf {
        paths.data_dir.clone()
    }

    fn arguments(&self, profile: &Path) -> Vec<OsString> {
        match self.engine {
            Engine::Chromium => {
                let mut directory = OsString::from("--user-data-dir=");
                directory.push(profile);
                vec![
                    format!("--app={LOGIN_URL}").into(),
                    directory,
                    "--remote-debugging-pipe".into(),
                    "--no-first-run".into(),
                    "--no-default-browser-check".into(),
                    // Started as administrator, the browser would restart
                    // itself without the pipes.
                    "--do-not-de-elevate".into(),
                    "--window-size=1000,800".into(),
                ]
            }
            Engine::Firefox => vec![
                // Without this the first process exits once the window opens.
                "--wait-for-browser".into(),
                "--new-instance".into(),
                "--profile".into(),
                profile.into(),
                "--width".into(),
                "1000".into(),
                "--height".into(),
                "800".into(),
                LOGIN_URL.into(),
            ],
        }
    }

    /// Chromium gets the read and write ends of its DevTools pipes.
    pub(super) fn start(
        &self,
        profile: &Path,
        pipes: Option<(PipeReader, PipeWriter)>,
    ) -> io::Result<BrowserProcess> {
        let mut arguments = self.arguments(profile);
        let mut handles = Vec::new();
        if let Some((commands, replies)) = &pipes {
            handles = vec![commands.as_raw_handle(), replies.as_raw_handle()];
            arguments.push(
                format!(
                    "--remote-debugging-io-pipes={},{}",
                    handles[0] as usize, handles[1] as usize
                )
                .into(),
            );
        }
        BrowserProcess::spawn(&self.program, &arguments, &handles)
    }
}

fn detect(registered: impl Fn(&str) -> Option<PathBuf>, install_roots: &[PathBuf]) -> Vec<Browser> {
    BROWSERS
        .iter()
        .filter_map(|(engine, program, folder)| {
            let program = registered(program).or_else(|| {
                install_roots
                    .iter()
                    .map(|root| root.join(folder).join(program))
                    .find(|path| path.is_file())
            })?;
            Some(Browser {
                engine: *engine,
                program,
            })
        })
        .collect()
}

pub(super) fn installed_browsers() -> Vec<Browser> {
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(env_dir)
        .collect();
    detect(app_path, &roots)
}

/// The data folder sits in the user's own AppData, whose permissions keep
/// other accounts out, and a new folder inherits them.
pub(super) fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)
}

/// Windows reuses process IDs quickly, so the program name has to match too.
pub(super) fn shell_is_running(pid: u32) -> bool {
    let own_name = std::env::current_exe()
        .ok()
        .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()));
    processes()
        .iter()
        .any(|(id, name)| *id == pid && own_name.as_ref().is_none_or(|own| own == name))
}

/// The job object already closes every browser process.
pub(super) fn kill_leftovers(_profile: &Path) {}

/// Waits up to 100 ms for data or for the other end to close.
pub(super) fn wait_readable(pipe: &PipeReader) -> bool {
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        let mut available = 0;
        // SAFETY: the pipe is open and `available` outlives the call.
        let result = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                &mut available,
                null_mut(),
            )
        };
        if result == 0 {
            return io::Error::last_os_error().raw_os_error() == Some(ERROR_BROKEN_PIPE as i32);
        }
        if available > 0 {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A browser and everything it starts. Windows ends the whole job when its
/// last handle closes, which also covers a shell that crashed.
pub(super) struct BrowserProcess {
    process: OwnedHandle,
    job: OwnedHandle,
}

impl BrowserProcess {
    /// `inherited` are the only handles the browser receives.
    fn spawn(program: &Path, arguments: &[OsString], inherited: &[HANDLE]) -> io::Result<Self> {
        let mut command_line = Vec::new();
        push_quoted(&mut command_line, program.as_os_str());
        for argument in arguments {
            command_line.push(u16::from(b' '));
            push_quoted(&mut command_line, argument);
        }
        command_line.push(0);
        let program = wide(program);
        let job = kill_on_close_job()?;
        for handle in inherited {
            // SAFETY: the caller keeps the handles open during this call.
            check(unsafe {
                SetHandleInformation(*handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)
            })?;
        }

        let jobs = [job.as_raw_handle()];
        let mut attributes = AttributeList::new(2)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        if !inherited.is_empty() {
            attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited)?;
        }
        // SAFETY: the strings are null-terminated, the attribute list and the
        // slices it points to live until the call returns, and both returned
        // handles are owned from then on.
        unsafe {
            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = attributes.as_mut_ptr();
            let mut info: PROCESS_INFORMATION = std::mem::zeroed();
            check(CreateProcessW(
                program.as_ptr(),
                command_line.as_mut_ptr(),
                null(),
                null(),
                i32::from(!inherited.is_empty()),
                EXTENDED_STARTUPINFO_PRESENT,
                null(),
                null(),
                &startup.StartupInfo,
                &mut info,
            ))?;
            drop(OwnedHandle::from_raw_handle(info.hThread));
            Ok(Self {
                process: OwnedHandle::from_raw_handle(info.hProcess),
                job,
            })
        }
    }

    pub(super) fn exited(&mut self) -> bool {
        self.wait(Duration::ZERO)
    }

    pub(super) fn wait(&mut self, limit: Duration) -> bool {
        // SAFETY: the process handle is open for as long as `self`.
        let result =
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), limit.as_millis() as u32) };
        result != WAIT_TIMEOUT
    }

    fn active_processes(&self) -> u32 {
        // SAFETY: the buffer is the structure this information class fills.
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let result = QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            );
            if result == 0 { 0 } else { info.ActiveProcesses }
        }
    }
}

impl Drop for BrowserProcess {
    /// Waits until the job is empty: Windows cannot delete the profile while
    /// a process still has files open in it.
    fn drop(&mut self) {
        // SAFETY: the job only contains this browser.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.active_processes() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn kill_on_close_job() -> io::Result<OwnedHandle> {
    // SAFETY: the handle is checked before it is owned, and the structure
    // matches the information class.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        Ok(job)
    }
}

struct AttributeList {
    buffer: Vec<usize>,
}

impl AttributeList {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0;
        // SAFETY: the first call only reports the size the second one needs.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
            let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
            check(InitializeProcThreadAttributeList(
                buffer.as_mut_ptr().cast(),
                count,
                0,
                &mut size,
            ))?;
            Ok(Self { buffer })
        }
    }

    fn as_mut_ptr(&mut self) -> *mut core::ffi::c_void {
        self.buffer.as_mut_ptr().cast()
    }

    /// `handles` must stay alive until the process has been created.
    fn set(&mut self, attribute: u32, handles: &[HANDLE]) -> io::Result<()> {
        // SAFETY: the list was initialized and `handles` is a valid slice.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.as_mut_ptr(),
                0,
                attribute as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: `new` only returns initialized lists.
        unsafe { DeleteProcThreadAttributeList(self.as_mut_ptr()) };
    }
}

/// Quotes one argument the way Windows programs split their command line.
fn push_quoted(line: &mut Vec<u16>, argument: &OsStr) {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let plain = |unit| unit != QUOTE && unit != u16::from(b' ') && unit != u16::from(b'\t');
    if !argument.is_empty() && argument.encode_wide().all(plain) {
        line.extend(argument.encode_wide());
        return;
    }
    line.push(QUOTE);
    let mut backslashes = 0;
    for unit in argument.encode_wide() {
        if unit == BACKSLASH {
            backslashes += 1;
        } else {
            if unit == QUOTE {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(unit);
    }
    line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
    line.push(QUOTE);
}

/// A program that rejects its arguments and exits.
#[cfg(test)]
pub(super) fn broken(engine: Engine, _root: &Path) -> Browser {
    Browser {
        engine,
        program: env_dir("SystemRoot").unwrap().join(r"System32\where.exe"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::scratch;
    use super::*;

    fn quoted(argument: &str) -> String {
        let mut line = Vec::new();
        push_quoted(&mut line, OsStr::new(argument));
        String::from_utf16(&line).unwrap()
    }

    #[test]
    fn arguments_are_quoted_for_windows() {
        assert_eq!(quoted(r"C:\My Profile"), r#""C:\My Profile""#);
        assert_eq!(quoted(r"C:\my end\"), r#""C:\my end\\""#);
        assert_eq!(quoted(r"C:\plain\"), r"C:\plain\");
        assert_eq!(quoted(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn finds_registered_and_unregistered_browsers() {
        let root = scratch("detect");
        let folder = root.join(r"Mozilla Firefox");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("firefox.exe"), "").unwrap();
        let edge = PathBuf::from(r"C:\Edge\msedge.exe");
        let found = detect(
            |name| (name == "msedge.exe").then(|| edge.clone()),
            std::slice::from_ref(&root),
        );
        assert_eq!(
            found,
            [
                Browser {
                    engine: Engine::Chromium,
                    program: edge,
                },
                Browser {
                    engine: Engine::Firefox,
                    program: folder.join("firefox.exe"),
                },
            ]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dropping_a_browser_ends_its_whole_process_tree() {
        let system = env_dir("SystemRoot").unwrap().join("System32");
        let mut process = BrowserProcess::spawn(
            &system.join("cmd.exe"),
            &["/c".into(), "ping -n 60 127.0.0.1".into()],
            &[],
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while process.active_processes() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(process.active_processes() >= 2);
        assert!(!process.exited());
        // SAFETY: only looks at the job before and after its processes end.
        unsafe { TerminateJobObject(process.job.as_raw_handle(), 1) };
        assert!(process.wait(Duration::from_secs(5)));
        while process.active_processes() > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(process.active_processes(), 0);
    }
}
