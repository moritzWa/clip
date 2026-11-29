//! Best-effort foreground Chrome attribution, not an atomic copy/tab association.
//! Only explicitly submitted jobs can request Automation consent or read tabs.
//! Native PID-addressed Apple Events avoid launching a browser, running scripts,
//! or relying on ScriptingBridge's Objective-C exceptions/dictionary loading.
//! The consumer must still reject a changed pasteboard generation and token.

use std::{
    collections::HashSet,
    ffi::{c_long, c_void},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};

const MAX_QUEUE_AGE: Duration = Duration::from_millis(250);
const MAX_TOTAL_AGE: Duration = Duration::from_millis(1500);
const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct Context {
    pub pid: i32,
    pub bundle: String,
    /// NSRunningApplication.launchDate.timeIntervalSince1970, without rounding.
    pub launched: f64,
}

pub fn supports(bundle: &str) -> bool {
    matches!(
        bundle,
        "com.google.Chrome" | "com.google.Chrome.beta" | "com.google.Chrome.canary"
    )
}

pub struct Job {
    pub entry_id: String,
    pub token: String,
    pub change: isize,
    pub context: Context,
    pub captured_at: Instant,
}

pub struct Completed {
    pub entry_id: String,
    pub token: String,
    pub change: isize,
    pub url: String,
    pub title: String,
    pub captured_at: Instant,
}

pub struct Worker {
    pub results: Receiver<Completed>,
    jobs: SyncSender<Job>,
}

impl Worker {
    /// Starts an idle serial worker. Does not inspect apps or query permission.
    pub fn new() -> Self {
        let (jobs, pending) = mpsc::sync_channel::<Job>(2);
        let (finished, results) = mpsc::sync_channel(8);
        // A failed spawn leaves a disconnected sender; submit simply returns false.
        let _ = std::thread::Builder::new()
            .name("browser-source".into())
            .spawn(move || {
                let mut permissions = Permissions::default();
                while let Ok(job) = pending.recv() {
                    let completed = autoreleasepool(|_| capture(job, &mut permissions));
                    if let Some(completed) = completed {
                        match finished.try_send(completed) {
                            Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
                            Err(mpsc::TrySendError::Disconnected(_)) => break,
                        }
                    }
                }
            });
        Self { results, jobs }
    }

    /// Never blocks the caller, including while the worker is in a consent dialog.
    pub fn submit(&self, job: Job) -> bool {
        valid_context(&job.context)
            && fresh(job.captured_at, MAX_QUEUE_AGE)
            && self.jobs.try_send(job).is_ok()
    }
}

fn valid_context(context: &Context) -> bool {
    context.pid > 0 && supports(&context.bundle) && context.launched.is_finite()
}

fn fresh(captured_at: Instant, limit: Duration) -> bool {
    Instant::now()
        .checked_duration_since(captured_at)
        .is_some_and(|age| age <= limit)
}

/// NSRunningApplication and NSWorkspace are safe to inspect off the main thread.
/// Require the original launch date as well as PID/bundle to reject PID reuse.
fn same_front_process(context: &Context) -> bool {
    if !valid_context(context) {
        return false;
    }
    let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(context.pid)
    else {
        return false;
    };
    !app.isTerminated()
        && app
            .bundleIdentifier()
            .is_some_and(|id| id.to_string() == context.bundle)
        && app
            .launchDate()
            .is_some_and(|date| date.timeIntervalSince1970() == context.launched)
        && NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .is_some_and(|front| front.processIdentifier() == context.pid)
}

#[derive(Default)]
struct Permissions {
    attempted: HashSet<String>,
    denied: HashSet<String>,
}

impl Permissions {
    fn allow(&mut self, context: &Context, target: &Desc) -> bool {
        // Ask only if the OS explicitly says consent is needed. Never retry a
        // denied prompt. Still notice grants made later in System Settings.
        let status = permission(target, false);
        if status == 0 {
            return true;
        }
        if self.denied.contains(&context.bundle) {
            return false;
        }
        if status == -1743 {
            self.denied.insert(context.bundle.clone());
            return false;
        }
        if status != -1744 || !self.attempted.insert(context.bundle.clone()) {
            return false;
        }
        let granted = permission(target, true) == 0;
        if !granted {
            self.denied.insert(context.bundle.clone());
        }
        granted
    }
}

fn capture(job: Job, permissions: &mut Permissions) -> Option<Completed> {
    if !fresh(job.captured_at, MAX_QUEUE_AGE) || !same_front_process(&job.context) {
        return None;
    }
    let target = Desc::data(code(*b"kpid"), &job.context.pid.to_ne_bytes())?;
    if !permissions.allow(&job.context, &target) {
        return None;
    }
    // Consent can take minutes. Never attribute that old copy after it returns.
    let query = Query {
        context: &job.context,
        captured_at: job.captured_at,
        target,
    };
    let (url, title) = query.read()?;
    Some(Completed {
        entry_id: job.entry_id,
        token: job.token,
        change: job.change,
        url,
        title,
        captured_at: job.captured_at,
    })
}

struct Query<'a> {
    context: &'a Context,
    captured_at: Instant,
    target: Desc,
}

impl Query<'_> {
    fn current(&self) -> bool {
        fresh(self.captured_at, MAX_TOTAL_AGE) && same_front_process(self.context)
    }

    fn read(&self) -> Option<(String, String)> {
        if !self.current() {
            return None;
        }
        let mut root = Desc::empty();
        let mut first = Desc::data(code(*b"long"), &1_i32.to_ne_bytes())?;
        let mut window = Desc::object(code(*b"cwin"), &mut root, code(*b"indx"), &mut first)?;
        // Chrome exposes mode in its dictionary. Fail closed if unavailable,
        // rather than risk recording an incognito URL on an unexpected version.
        if self.property(&mut window, *b"mode")? != "normal" {
            return None;
        }
        let window_id = self.property(&mut window, *b"ID  ")?;
        let mut tab = Desc::property(&mut window, *b"acTa")?;
        let tab_id = self.property(&mut tab, *b"ID  ")?;
        if window_id.is_empty() || tab_id.is_empty() {
            return None;
        }
        let url = self.property(&mut tab, *b"URL ")?;
        let title = self.property(&mut tab, *b"pnam")?;
        // These specifiers resolve the *current* front window/active tab each
        // time, not just the original object. Refuse observed selection changes
        // and navigation. ABA changes between events cannot be ruled out.
        if self.property(&mut tab, *b"URL ")? != url
            || self.property(&mut tab, *b"ID  ")? != tab_id
            || self.property(&mut window, *b"ID  ")? != window_id
            || self.property(&mut window, *b"mode")? != "normal"
            || !self.current()
            || !valid_url(&url)
        {
            return None;
        }
        Some((url, title))
    }

    fn property(&self, container: &mut Desc, property: [u8; 4]) -> Option<String> {
        if !self.current() {
            return None;
        }
        let specifier = Desc::property(container, property)?;
        let mut event = Desc::empty();
        let mut reply = Desc::empty();
        // SAFETY: All descriptors are initialized and owned for the entire call.
        // Only core/getd is sent; no activation, launch or JavaScript commands.
        unsafe {
            ok(AECreateAppleEvent(
                code(*b"core"),
                code(*b"getd"),
                &self.target,
                -1,
                0,
                &mut event,
            ))?;
            ok(AEPutParamDesc(&mut event, code(*b"----"), &specifier))?;
            let remaining = MAX_TOTAL_AGE.checked_sub(self.captured_at.elapsed())?;
            // Apple Events uses 1/60-second ticks. Never exceed the remaining
            // overall budget or the one-second per-event limit.
            let ticks = ((remaining.as_millis() * 60 / 1000).min(60)) as c_long;
            if ticks < 1 {
                return None;
            }
            // kAEWaitReply | kAENeverInteract | kAEDontRecord.
            if AESendMessage(&event, &mut reply, 0x3 | 0x10 | 0x1000, ticks) != 0 {
                return None;
            }
            if !self.current() {
                return None;
            }
            let mut error = Desc::empty();
            if AEGetParamDesc(&reply, code(*b"errn"), code(*b"long"), &mut error) == 0 {
                let bytes = error.bytes()?;
                if bytes.as_slice() != 0_i32.to_ne_bytes() {
                    return None;
                }
            }
            let mut result = Desc::empty();
            ok(AEGetParamDesc(
                &reply,
                code(*b"----"),
                code(*b"utf8"),
                &mut result,
            ))?;
            String::from_utf8(result.bytes()?).ok()
        }
    }
}

fn valid_url(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_TEXT_BYTES || url.chars().any(char::is_control) {
        return false;
    }
    // Do not store chrome://, data:, javascript:, local files or credentials.
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
}

fn permission(target: &Desc, ask: bool) -> i32 {
    // SAFETY: The PID descriptor is live. This can block only the serial worker.
    unsafe {
        AEDeterminePermissionToAutomateTarget(target, code(*b"core"), code(*b"getd"), u8::from(ask))
    }
}

const fn code(bytes: [u8; 4]) -> u32 {
    u32::from_be_bytes(bytes)
}
fn ok(status: i16) -> Option<()> {
    (status == 0).then_some(())
}

// AEDataModel.h uses #pragma pack(push, 2), including on 64-bit macOS. Size and
// timeout are C long, but OSErr is i16, OSStatus i32, and Boolean u8.
#[repr(C, packed(2))]
struct Desc {
    kind: u32,
    handle: *mut c_void,
}

impl Desc {
    fn empty() -> Self {
        Self {
            kind: code(*b"null"),
            handle: std::ptr::null_mut(),
        }
    }

    fn data(kind: u32, bytes: &[u8]) -> Option<Self> {
        let mut desc = Self::empty();
        // SAFETY: Input slice and output descriptor are valid for this call.
        unsafe {
            ok(AECreateDesc(
                kind,
                bytes.as_ptr().cast(),
                bytes.len() as c_long,
                &mut desc,
            ))?;
        }
        Some(desc)
    }

    fn object(class: u32, container: &mut Self, form: u32, key: &mut Self) -> Option<Self> {
        let mut result = Self::empty();
        // SAFETY: disposeInputs=false keeps inputs owned by their Rust values.
        unsafe {
            ok(CreateObjSpecifier(
                class,
                container,
                form,
                key,
                0,
                &mut result,
            ))?;
        }
        Some(result)
    }

    fn property(container: &mut Self, property: [u8; 4]) -> Option<Self> {
        // FourCharCodes in descriptor data use native endian, unlike their
        // textual spelling. The same applies to PID and integer descriptors.
        let mut key = Self::data(code(*b"type"), &code(property).to_ne_bytes())?;
        Self::object(code(*b"prop"), container, code(*b"prop"), &mut key)
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        // SAFETY: self owns a live descriptor; the destination is sized first.
        unsafe {
            let len = usize::try_from(AEGetDescDataSize(self)).ok()?;
            if len > MAX_TEXT_BYTES {
                return None;
            }
            let mut bytes = vec![0; len];
            ok(AEGetDescData(
                self,
                bytes.as_mut_ptr().cast(),
                len as c_long,
            ))?;
            Some(bytes)
        }
    }
}

impl Drop for Desc {
    fn drop(&mut self) {
        // SAFETY: Every initialized descriptor is disposed exactly once.
        unsafe {
            AEDisposeDesc(self);
        }
    }
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn AECreateDesc(kind: u32, data: *const c_void, size: c_long, result: *mut Desc) -> i16;
    fn AEDisposeDesc(desc: *mut Desc) -> i16;
    fn CreateObjSpecifier(
        class: u32,
        container: *mut Desc,
        form: u32,
        key: *mut Desc,
        dispose: u8,
        result: *mut Desc,
    ) -> i16;
    fn AECreateAppleEvent(
        class: u32,
        id: u32,
        target: *const Desc,
        return_id: i16,
        transaction: i32,
        result: *mut Desc,
    ) -> i16;
    fn AEPutParamDesc(event: *mut Desc, key: u32, desc: *const Desc) -> i16;
    fn AEGetParamDesc(event: *const Desc, key: u32, kind: u32, result: *mut Desc) -> i16;
    fn AEGetDescDataSize(desc: *const Desc) -> c_long;
    fn AEGetDescData(desc: *const Desc, data: *mut c_void, size: c_long) -> i16;
    fn AESendMessage(event: *const Desc, reply: *mut Desc, mode: i32, timeout: c_long) -> i32;
    fn AEDeterminePermissionToAutomateTarget(
        target: *const Desc,
        class: u32,
        id: u32,
        ask: u8,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_allowlist_is_exact() {
        for bundle in [
            "com.google.Chrome",
            "com.google.Chrome.beta",
            "com.google.Chrome.canary",
        ] {
            assert!(supports(bundle));
        }
        for bundle in [
            "com.google.Chrome.dev",
            "org.chromium.Chromium",
            "com.google.Chrome.helper",
            "",
        ] {
            assert!(!supports(bundle));
        }
    }

    #[test]
    fn expired_and_future_jobs_are_rejected() {
        assert!(fresh(Instant::now(), MAX_QUEUE_AGE));
        assert!(!fresh(
            Instant::now() - Duration::from_millis(251),
            MAX_QUEUE_AGE
        ));
        assert!(!fresh(
            Instant::now() - Duration::from_millis(1501),
            MAX_TOTAL_AGE
        ));
        assert!(!fresh(
            Instant::now() + Duration::from_secs(10),
            MAX_TOTAL_AGE
        ));
    }

    #[test]
    fn only_web_urls_without_credentials_are_kept() {
        assert!(valid_url("https://example.com/path?q=a#part"));
        assert!(valid_url("http://localhost:3000/"));
        for url in [
            "",
            "chrome://settings",
            "file:///tmp/x",
            "data:text/plain,x",
            "javascript:alert(1)",
            "https://user:secret@example.com/",
            "https://example.com/\n",
        ] {
            assert!(!valid_url(url));
        }
    }

    #[test]
    fn descriptor_layout_matches_packed_macos_abi() {
        assert_eq!(
            std::mem::size_of::<Desc>(),
            4 + std::mem::size_of::<*mut c_void>()
        );
        assert_eq!(std::mem::align_of::<Desc>(), 2);
    }
}
