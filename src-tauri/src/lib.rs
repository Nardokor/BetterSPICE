//! BetterSPICE desktop shell (Tauri 2).
//!
//! Commands (invoke from the UI with `@tauri-apps/api/core` `invoke`):
//! - `open_file({ title?, filters? }) -> { path, text } | null`
//! - `save_file({ text, path?, suggestedName?, filters? }) -> path | null` (no `path`: shows Save dialog)
//! - `save_bytes({ base64, suggestedName?, filters?, title? }) -> path | null` (binary files such as PNG, always the Save dialog)
//! - `read_text({ path }) -> string`, `write_text({ path, text })`
//! - `read_sheet_text({ circuit, file }) -> string`, `write_sheet_text({ circuit, file, text })`: a module file (a sheet's `file`), only inside the folder of `circuit`, links resolved
//! - `simulate({ json | doc, analysis, params, path? }) -> result` (bs-engine, or ngspice with vendor models via
//!   accurate.rs, same result shape; worker thread; rejects with Diag[])
//! - `simulate_progress({ id? })`, `simulate_cancel({ id? })` (`id`: the `params.runId` of one run: only its progress, only it stopped), `simulate_cancel_group({ group })` (the runs with that `params.runGroup`)
//! - packed.rs: `simulate_live({ names?, width?, stop? })` (the transient in flight, thinned, for the plot),
//!   `csv_begin({ text, suggestedName?, directory? })` + `csv_append({ path, text, last? })` (a big CSV in pieces)
//! - `validate({ json }) -> Diag[]`
//! - `list_examples() -> ExampleInfo[]`
//! - `verify_circuit({ json, path? }) -> CircuitResult` (bs-engine vs ngspice, MCP verify_circuit)
//! - `user_parts_dir() -> path` (creates %APPDATA%/BetterSPICE/parts), `list_dir({ path }) -> name[]`, `remove_file({ path })`
//! - `report({ json, path?, out?, fftProbe?, schematicSvg? }) -> html`, `report_progress()`, `report_cancel()`
//! - `verification_status() -> [{device, class, analyses, analyses_pass, worst, approx_pct?}]` (self-contained circuit report, see report.rs)
//! - `watch_file({ path })` / `unwatch_file()`: emits `file://changed` `{ path, text }` on external writes
//! - desktop.rs: `recent_files`, `add_recent`, `clear_recent`, `take_open_requests`, `set_dirty`, `close_now`, `quit_app`, `open_log_folder`, `lang_packs`, `open_lang_folder`, `save_lang_pack`, `save_new_lang_pack`, `app_info`,
//!   `held_hotkeys({ keys })` (the keys another program holds as a global hotkey, hotkeys.rs)
//!   (events `app://recent`, `app://open-files`, `app://save-and-close`); window state and single instance
//! - `agent_reply`, `agent_emit`, `agent_info`: the in-webview side of the control API (see agent_api.rs)
//! - `browser_open`: View > Open in browser (browser.rs: `--browser` serves this UI to a browser on 127.0.0.1:47810)
//! - `open_website() -> url`: Help > BetterSPICE website, https://bspicesim.com in the default browser (browser.rs)

/// `eprintln!` plus a line in `%APPDATA%/BetterSPICE/betterspice.log`: the release app has no console (windows
/// subsystem), so everything it reported on stderr used to vanish. The log is the place to look (About shows it).
macro_rules! log {
    ($($t:tt)*) => { $crate::desktop::log_line(&format!($($t)*)) };
}

mod accurate;
mod agent_api;
mod bugreport; // 1.0.0: Help > Report a problem > Send
mod bom; // File > Export bill of materials: bom_build over bs_cli::bom
mod schexport; // File > Export EasyEDA Pro project / KiCad schematic over bs_cli::export_easyeda and kicad_export
mod browser; // 0.8.2: the app in a web browser (betterspice --browser, View > Open in browser)
mod cmd_error; // the plain-message error of a desktop command
mod commands;
mod desktop;
mod hotkeys; // 0.7.1: keys another program holds as a global hotkey (Keyboard shortcuts marks them)
mod import; // AG8: import_file
mod live_native; // 0.5.0: the live engine of heavy circuits, natively (bslive URI scheme)
mod models;
mod packed;
mod report;
mod testdialog; // test builds only (feature test-dialogs): a queue file answers the native file dialogs
mod testscale; // test builds only (feature test-dialogs): 125 % and 150 % display scaling of the WebView2
mod update;
mod watcher;
#[cfg(test)]
mod tests;

/// A new window may open `about:blank` only. The UI pops scopes out into such windows and renders into them
/// itself (same origin, same JS state); every other request (a link with target=_blank, a script, another page) is
/// denied.
fn new_window_url_allowed(url: &str) -> bool {
    url == "about:blank"
}

/// The answer to a page of the app that asks for a device. The main window may use the microphone: the Faust tab's live
/// input (ui/src/faust/live.ts) asks only when the user picks it, and the system still asks once for the app (macOS:
/// `NSMicrophoneUsageDescription` in Info.plist, Windows: Settings > Privacy > Microphone). Without this answer
/// WebKitGTK refuses and WebView2 shows a prompt of its own. Anything else: the webview's own default.
fn permission_for(label: &str, kind: tauri::webview::PermissionKind) -> tauri::webview::PermissionResponse {
    use tauri::webview::{PermissionKind, PermissionResponse};
    if kind == PermissionKind::Microphone && label == "main" {
        PermissionResponse::Allow
    } else {
        PermissionResponse::Default
    }
}

/// WebKitGTK gives a page no `navigator.mediaDevices` unless its media-stream setting is on (it is off by default;
/// WebView2 and WKWebView have it on), so the Faust tab's live input needs it. Set on the main window as soon as it is
/// built, before its page runs. The permission itself is [`permission_for`].
#[cfg(target_os = "linux")]
fn enable_media_stream(w: &tauri::WebviewWindow) {
    let _ = w.with_webview(|pw| {
        use webkit2gtk::{SettingsExt, WebViewExt};
        if let Some(s) = pw.inner().settings() {
            s.set_enable_media_stream(true);
        }
    });
}

/// The main window is built here (not from tauri.conf.json, where it has `create: false`) so it can allow
/// `window.open("about:blank")` (see [`new_window_url_allowed`]).
fn create_main_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    use std::sync::atomic::{AtomicU32, Ordering};
    use tauri::webview::NewWindowResponse;
    let cfg = app.config().app.windows.iter().find(|w| w.label == "main").cloned().ok_or_else(|| tauri::Error::WindowNotFound)?;
    let app_ = app.clone();
    let next = AtomicU32::new(1);
    let _main = tauri::WebviewWindowBuilder::from_config(app, &cfg)?
        .visible(false)
        // the page sets document.title to "<file> • - BetterSPICE": the taskbar tells windows and unsaved work apart
        .on_document_title_changed(|w, title| {
            let _ = w.set_title(&title);
        })
        .on_new_window(move |url, features| {
            if !new_window_url_allowed(url.as_str()) {
                return NewWindowResponse::Deny;
            }
            let label = format!("popout-{}", next.fetch_add(1, Ordering::Relaxed));
            match tauri::WebviewWindowBuilder::new(&app_, label, tauri::WebviewUrl::External(url))
                .window_features(features)
                .title("BetterSPICE")
                .background_color(tauri::window::Color(13, 13, 13, 255))
                .theme(Some(tauri::Theme::Dark))
                .on_document_title_changed(|w, title| {
                    let _ = w.set_title(&title);
                })
                .build()
            {
                Ok(window) => NewWindowResponse::Create { window },
                Err(e) => {
                    log!("BetterSPICE could not open a pop-out window: {e}");
                    NewWindowResponse::Deny
                }
            }
        })
        .build()?;
    #[cfg(target_os = "linux")]
    enable_media_stream(&_main);
    Ok(())
}

/// Browser mode: a hidden webview that only carries Tauri's command dispatcher for the page in the browser
/// (browser.rs). It is called "main" so the app's capability and the commands that look for the main window apply.
/// Built from the main window's own config: WebView2 lets a second process share the profile folder of a running
/// window only with the same browser arguments (else "The group or resource is not in the correct state").
fn create_browser_host(app: &tauri::AppHandle) -> tauri::Result<()> {
    let mut cfg = app.config().app.windows.iter().find(|w| w.label == "main").cloned().ok_or_else(|| tauri::Error::WindowNotFound)?;
    cfg.url = tauri::WebviewUrl::App("browser-host.html".into());
    cfg.title = "BetterSPICE (browser mode)".into();
    cfg.visible = false;
    cfg.skip_taskbar = true;
    cfg.center = false;
    tauri::WebviewWindowBuilder::from_config(app, &cfg)?.build()?;
    Ok(())
}

/// The environment change the Linux WebView needs, as a decision a test can call: force WebKitGTK off its DMA-BUF
/// renderer (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) on Linux, and only when the user has not set the variable themselves.
/// WebKitGTK aborts with "Could not create GBM EGL display: EGL_NOT_INITIALIZED" when it cannot open the GPU through
/// the libraries it was given (NixOS running the AppImage, some NVIDIA and VM setups). With it off WebKitGTK still
/// composites and runs WebGL on the GPU; only the zero-copy DMA-BUF path is skipped. A value the user set (e.g.
/// `WEBKIT_DISABLE_DMABUF_RENDERER=0`) is left alone. None on every other system.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // called by linux_webkit_env on Linux and by the guard test
fn webkit_dmabuf_setting(target_os: &str, current: Option<&std::ffi::OsStr>) -> Option<&'static str> {
    if target_os != "linux" || current.is_some() {
        return None;
    }
    Some("1")
}

/// Linux only, before any WebView exists: apply [`webkit_dmabuf_setting`].
#[cfg(target_os = "linux")]
fn linux_webkit_env() {
    if let Some(value) = webkit_dmabuf_setting(std::env::consts::OS, std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").as_deref()) {
        // called first thing in run(), before Tauri, GTK or any other thread is started (set_var is not thread-safe)
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", value);
    }
}

/// What the command line asks this process to do, decided before any window or Tauri code exists. `--apply-patch`
/// (and `--recover-patch`) is the patch step under pkexec or as Windows administrator (update.rs); `--ngspice-worker` is a worker process of a parameter step. Anything
/// else starts the app.
#[derive(Debug, PartialEq, Eq)]
enum StartCommand {
    NgspiceWorker,
    ApplyPatch,
    App,
}

fn start_command(args: &[String]) -> StartCommand {
    match args.get(1).map(String::as_str) {
        Some("--ngspice-worker") => StartCommand::NgspiceWorker,
        Some("--apply-patch" | "--recover-patch") => StartCommand::ApplyPatch,
        _ => StartCommand::App,
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().collect();
    match start_command(&args) {
        // a worker process for parallel ngspice runs (a parameter step's values side by side): no window, no Tauri
        StartCommand::NgspiceWorker => std::process::exit(bs_ngspice::worker_main()),
        // the patch step under pkexec or as Windows administrator: no window, no Tauri (update.rs)
        StartCommand::ApplyPatch => std::process::exit(update::apply_patch_cli(&args)),
        StartCommand::App => {}
    }
    // browser mode while one already runs: only a new tab
    let in_browser = browser::requested();
    if in_browser {
        if let Some(url) = browser::running_url() {
            browser::open_url(&url);
            return;
        }
    }
    update::at_start();
    #[cfg(target_os = "linux")]
    linux_webkit_env();
    desktop::log_panics();
    let mut builder = tauri::Builder::default();
    if !in_browser {
        // first: a second launch (double-clicked .bsc while the app runs) hands its files to this window and exits.
        // Not in browser mode: that process must start beside the window, and opened files stay the window's.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, cwd| desktop::on_second_instance(app, argv, cwd)));
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .on_permission_request(|w, kind| permission_for(w.label(), kind))
        .manage(watcher::WatchState::default())
        .manage(desktop::DesktopState::default())
        .manage(update::UpdateState::default())
        .register_asynchronous_uri_scheme_protocol("bslive", |_ctx, request, responder| live_native::handle(request, responder))
        .setup(move |app| {
            // Everything here runs on the main thread before the event loop starts, i.e. before the window can paint.
            // Timed into betterspice.log so a slow start can be told apart from a slow page.
            use tauri::Manager;
            let t0 = std::time::Instant::now();
            // Threads: Auto (cores - 1, or BSPICE_THREADS) until the UI sends its saved setting (set_threads)
            bs_cli::threads::apply(bs_engine::threads::setting());
            bs_cli::threads::enable_ngspice_workers(&["--ngspice-worker"]);
            if in_browser {
                create_browser_host(app.handle())?;
                let url = browser::start(app.handle().clone()).map_err(|e| {
                    log!("BetterSPICE browser mode cannot start: {e}");
                    e
                })?;
                browser::open_url(&url);
            } else {
                // before the page asks (take_unclean_exit): did the last run end the normal way?
                desktop::note_start();
                create_main_window(app.handle())?;
            }
            let t_window = t0.elapsed();
            // the window is built hidden and shown once it has its saved size and place (it used to appear centred
            // and then jump). Browser mode's host window stays hidden.
            if !in_browser {
                desktop::restore_window(app.handle());
                if let Some(w) = app.get_webview_window("main") {
                    if let Err(e) = w.show() {
                        log!("BetterSPICE: cannot show the main window: {e}");
                    }
                }
            }
            let t_shown = t0.elapsed();
            desktop::queue_startup_files(app.handle());
            // the control API (token file, socket bind) starts off the main thread: nothing in it is needed to paint
            let h = app.handle().clone();
            if let Err(e) = std::thread::Builder::new().name("bs-control-api".into()).spawn(move || agent_api::start(h)) {
                log!("BetterSPICE control API disabled: cannot start its thread: {e}");
            }
            let h = app.handle().clone();
            let _ = std::thread::Builder::new().name("bs-update-recover".into()).spawn(move || update::recover_at_start(&h));
            log!("BetterSPICE startup: window built {t_window:?}, shown {t_shown:?}, setup done {:?} (main thread)", t0.elapsed());
            Ok(())
        })
        .on_window_event(desktop::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::open_file,
            commands::pick_file,
            commands::save_file,
            commands::save_bytes,
            commands::read_text,
            commands::write_text,
            commands::read_sheet_text,
            commands::write_sheet_text,
            commands::simulate,
            commands::simulate_progress,
            commands::simulate_cancel,
            commands::simulate_cancel_group,
            commands::set_threads,
            packed::simulate_packed,
            packed::simulate_chunk,
            packed::memory_available,
            packed::simulate_live,
            packed::csv_begin,
            packed::csv_append,
            bom::bom_build, schexport::sch_export_preview, schexport::sch_export_save, models::simulate_accurate, models::needs_accurate, models::export_accurate_deck, models::model_text, models::model_symbol, models::model_measure,
            commands::validate,
            import::import_file, import::pick_import_file, import::import_model,
            report::report,
            report::report_progress,
            report::report_cancel,
            report::verification_status,
            commands::list_examples,
            commands::manual_path,
            commands::open_manual,
            commands::user_parts_dir,
            commands::list_dir,
            commands::remove_file,
            commands::verify_circuit,
            commands::derate_circuit,
            desktop::recent_files,
            desktop::add_recent,
            desktop::clear_recent,
            desktop::take_open_requests,
            desktop::take_autosave_discarded,
            desktop::autosave_discard_done,
            desktop::take_unclean_exit,
            desktop::set_dirty,
            desktop::close_now,
            desktop::quit_app,
            desktop::open_log_folder,
            desktop::lang_packs,
            desktop::open_lang_folder,
            desktop::save_lang_pack,
            desktop::save_new_lang_pack,
            desktop::log_tail,
            desktop::app_info,
            desktop::held_hotkeys,
            update::update_status,
            update::update_check,
            update::update_install,
            update::update_cancel,
            update::update_restart,
            update::update_repair,
            update::patch_pick,
            update::patch_info,
            update::patch_apply,
            update::open_release_page,
            watcher::watch_file,
            watcher::unwatch_file,
            agent_api::agent_reply,
            agent_api::agent_emit,
            agent_api::agent_info,
            browser::browser_open,
            browser::open_website,
            browser::open_issue_page,
            bugreport::send_report,
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| {
            log!(
                "BetterSPICE failed to start the desktop window: {e}. Check that WebView2 is installed (https://developer.microsoft.com/microsoft-edge/webview2/)."
            );
            std::process::exit(1);
        });
}

/// The guards in this file that no command test can reach. Each test fails with its guard removed and passes with it.
#[cfg(test)]
mod guard_tests {
    use super::{new_window_url_allowed, start_command, update, webkit_dmabuf_setting, StartCommand};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_string()).collect()
    }

    /// A new window may open `about:blank` only. The UI pops its scopes out into such windows and renders into
    /// them itself; a link, a script or another page must be denied.
    #[test]
    fn a_new_window_may_open_about_blank_only() {
        assert!(new_window_url_allowed("about:blank"), "the UI's own pop-outs must open");
        for denied in [
            "",
            "about:srcdoc",
            "about:blank?x",
            "about:blank#x",
            "about:blank/",
            "https://example.com/",
            "http://127.0.0.1:5173/",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:window.open('about:blank')",
            "data:text/html,<script>window.open('about:blank')</script>",
            "blob:https://bspicesim.com/1",
        ] {
            assert!(!new_window_url_allowed(denied), "{denied:?} was allowed");
        }
    }

    /// `--apply-patch` is a command of its own, decided before any window or Tauri code, and a bad call of the
    /// patch step is refused with a non-zero exit instead of starting the app.
    #[test]
    fn the_patch_step_is_decided_before_any_window() {
        assert_eq!(start_command(&args(&["betterspice"])), StartCommand::App);
        assert_eq!(start_command(&args(&["betterspice", "circuit.bsc"])), StartCommand::App);
        assert_eq!(start_command(&args(&["betterspice", "--apply-patch", "x.bspatch", "--from", "1.1.0"])), StartCommand::ApplyPatch);
        assert_eq!(start_command(&args(&["betterspice", "--apply-patch"])), StartCommand::ApplyPatch);
        assert_eq!(start_command(&args(&["betterspice", "--recover-patch", "--answer", "0f0f0f0f0f0f0f0f"])), StartCommand::ApplyPatch);
        assert_eq!(start_command(&args(&["betterspice", "--ngspice-worker"])), StartCommand::NgspiceWorker);
        // only as the first argument: a file or a later flag that happens to read --apply-patch starts the app
        assert_eq!(start_command(&args(&["betterspice", "circuit.bsc", "--apply-patch"])), StartCommand::App);

        // the patch step itself refuses a bad call with exit 1, before a window could exist: no file, a missing file,
        // and a file that is not a patch
        let d = std::env::temp_dir().join(format!("bs-c22-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let junk = d.join("not-a-patch.bspatch");
        std::fs::write(&junk, b"not a patch").unwrap();
        let missing = d.join("missing.bspatch").to_string_lossy().into_owned();
        let junk = junk.to_string_lossy().into_owned();
        for a in [
            args(&["betterspice", "--apply-patch"]),
            args(&["betterspice", "--apply-patch", &missing]),
            args(&["betterspice", "--apply-patch", &junk, "--from", "1.1.0"]),
            args(&["betterspice", "--recover-patch"]),
            args(&["betterspice", "--recover-patch", "--answer", "../../x"]),
        ] {
            assert_eq!(update::apply_patch_cli(&a), 1, "{a:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The Linux WebView forces WebKitGTK off its DMA-BUF renderer through the environment: only on Linux, and
    /// only when the user has not set the variable themselves. The Linux run itself (the variable really in the
    /// process environment) is the Linux CI GUI job; this pins the decision.
    #[test]
    fn the_webkit_dmabuf_fix_is_linux_only_and_leaves_a_user_value_alone() {
        use std::ffi::OsStr;
        assert_eq!(webkit_dmabuf_setting("linux", None), Some("1"), "Linux without the variable must get the fix");
        for set in [OsStr::new("0"), OsStr::new("1"), OsStr::new(""), OsStr::new("false")] {
            assert_eq!(webkit_dmabuf_setting("linux", Some(set)), None, "a value the user set is left alone: {set:?}");
        }
        for other in ["windows", "macos", "freebsd", "ios"] {
            assert_eq!(webkit_dmabuf_setting(other, None), None, "{other}: the fix must not run outside Linux");
        }
    }
}
