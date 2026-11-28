//! Launch Services lookup and app-icon extraction on one bounded background worker.
use objc2::AnyThread;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
use objc2_foundation::{NSDictionary, NSString};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc::{self, Receiver, SyncSender},
};
pub struct AppIcons {
    jobs: SyncSender<(String, String, String)>,
    results: Receiver<(String, String)>,
    pending: HashSet<String>,
    cache: HashMap<String, String>,
}
impl AppIcons {
    pub fn new(dir: PathBuf) -> Self {
        let (jobs, incoming) = mpsc::sync_channel::<(String, String, String)>(32);
        let (out, results) = mpsc::sync_channel(32);
        std::thread::Builder::new()
            .name("clip-app-icons".into())
            .spawn(move || {
                while let Ok((key, name, bundle_path)) = incoming.recv() {
                    let path = dir.join(format!("app-{}.icon", crate::links::digest(&key)));
                    let result = autoreleasepool(|_| {
                        if path.is_file() {
                            return path.to_string_lossy().into_owned();
                        }
                        #[allow(deprecated)]
                        let bundle_path = url::Url::parse(&bundle_path)
                            .ok()
                            .and_then(|u| u.to_file_path().ok())
                            .unwrap_or_else(|| PathBuf::from(&bundle_path));
                        let app = if bundle_path.extension().is_some_and(|s| s == "app")
                            && bundle_path.is_dir()
                        {
                            Some(NSString::from_str(&bundle_path.to_string_lossy()))
                        } else {
                            NSWorkspace::sharedWorkspace()
                                .fullPathForApplication(&NSString::from_str(&name))
                                .or_else(|| {
                                    if name.contains('/') {
                                        return None;
                                    }
                                    let mut roots = vec![
                                        PathBuf::from("/Applications"),
                                        PathBuf::from("/System/Applications"),
                                        PathBuf::from("/System/Applications/Utilities"),
                                    ];
                                    if let Some(home) = std::env::var_os("HOME") {
                                        roots.push(PathBuf::from(home).join("Applications"));
                                    }
                                    roots
                                        .iter()
                                        .map(|p| {
                                            p.join(format!("{}.app", name.trim_end_matches(".app")))
                                        })
                                        .find(|p| p.join("Contents/Info.plist").is_file())
                                        .or_else(|| {
                                            let prefix = format!("{} ", name.to_lowercase());
                                            let mut matches = roots
                                                .iter()
                                                .filter_map(|p| std::fs::read_dir(p).ok())
                                                .flatten()
                                                .filter_map(Result::ok)
                                                .map(|e| e.path())
                                                .filter(|p| {
                                                    p.extension().is_some_and(|e| e == "app")
                                                        && p.file_stem().is_some_and(|s| {
                                                            s.to_string_lossy()
                                                                .to_lowercase()
                                                                .starts_with(&prefix)
                                                        })
                                                });
                                            let first = matches.next()?;
                                            matches.next().is_none().then_some(first)
                                        })
                                        .map(|p| NSString::from_str(&p.to_string_lossy()))
                                })
                        };
                        if let Some(app) = app {
                            let icon = NSWorkspace::sharedWorkspace().iconForFile(&app);
                            let mut frame = crate::design::rect(0.0, 0.0, 64.0, 64.0);
                            // Choose the small icon representation and encode just that bitmap,
                            // rather than serializing every full-size TIFF representation.
                            if let Some(cg) = unsafe {
                                icon.CGImageForProposedRect_context_hints(&mut frame, None, None)
                            } {
                                let bitmap = NSBitmapImageRep::initWithCGImage(
                                    NSBitmapImageRep::alloc(),
                                    &cg,
                                );
                                if let Some(data) = unsafe {
                                    bitmap.representationUsingType_properties(
                                        NSBitmapImageFileType::PNG,
                                        &NSDictionary::new(),
                                    )
                                } {
                                    let _ = std::fs::create_dir_all(&dir);
                                    if data.length() <= 4_000_000
                                        && std::fs::write(&path, data.to_vec()).is_ok()
                                    {
                                        return path.to_string_lossy().into_owned();
                                    }
                                }
                            }
                        }
                        String::new()
                    });
                    if out.send((key, result)).is_err() {
                        break;
                    }
                }
            })
            .expect("app icon worker");
        Self {
            jobs,
            results,
            pending: HashSet::new(),
            cache: HashMap::new(),
        }
    }
    pub fn path(&mut self, name: &str, bundle_path: &str) -> Option<PathBuf> {
        let key = if bundle_path.is_empty() {
            name
        } else {
            bundle_path
        };
        if name.is_empty() {
            return None;
        }
        if let Some(p) = self.cache.get(key) {
            return (!p.is_empty()).then(|| PathBuf::from(p));
        }
        if !self.pending.contains(key)
            && self
                .jobs
                .try_send((key.into(), name.into(), bundle_path.into()))
                .is_ok()
        {
            self.pending.insert(key.into());
        }
        None
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok((name, path)) = self.results.try_recv() {
            self.pending.remove(&name);
            if self.cache.len() >= 128 {
                self.cache.clear();
            }
            self.cache.insert(name, path);
            changed = true;
        }
        changed
    }
}
