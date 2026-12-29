mod actions;
mod commands;
mod hotkeys;
#[cfg(target_os = "macos")]
mod macos;
mod media;
mod shortcuts;
mod state;

use showtell_media::recorder::Input;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

fn main() {
    #[cfg(target_os = "macos")]
    prepend_homebrew_to_path();
    if hotkeys::send("panel") {
        return;
    }
    tauri::Builder::default()
        .plugin(hotkeys::plugin())
        .manage::<actions::Shared>(Arc::new(Mutex::new(state::Core::new())))
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::get_setup,
            commands::list_sources,
            commands::preview_source,
            commands::set_settings,
            commands::get_shortcuts,
            commands::set_shortcuts,
            commands::hold_shortcuts,
            commands::list_models,
            commands::set_model,
            commands::add_model,
            commands::remove_model,
            commands::list_library,
            commands::open_bundle,
            commands::load_bundle,
            commands::start_recording,
            commands::stop_recording,
            commands::toggle_pause,
            commands::toggle_draw,
            commands::toggle_overlay,
            commands::cancel_countdown,
            commands::mark,
            commands::go_idle,
            commands::retry,
            commands::draw_ready,
            commands::draw_commit,
            commands::draw_undo,
            commands::draw_clear,
            commands::copy_text,
            commands::reveal,
            commands::export_captions,
            commands::set_title,
            commands::set_mark_label,
            commands::attach_transcript,
            commands::import_media,
            commands::media_base,
            commands::request_permissions,
            commands::open_privacy,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            media::serve();
            WebviewWindowBuilder::new(app, "panel", WebviewUrl::App("index.html".into()))
                .title("showtell")
                .inner_size(1280.0, 800.0)
                .min_inner_size(960.0, 640.0)
                .decorations(false)
                .build()?;
            hotkeys::register(&handle);
            hotkeys::serve(handle.clone());
            actions::spawn_ticker(handle.clone());
            leave_on_signals(handle.clone())?;
            std::thread::spawn(move || {
                if let Err(e) = actions::engine() {
                    eprintln!("showtell: transcriber not ready: {e:#}");
                }
                actions::emit_state(&handle);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("run showtell")
        .run(|app, event| match event {
            // The panel is the app. While recording, the capsule would stay behind without it.
            RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { api, .. }, .. } if label == "panel" => {
                api.prevent_close();
                let app = app.clone();
                std::thread::spawn(move || actions::panel_closed(&app));
            }
            // What Esc does there. Without the surface, the app would go on drawing.
            RunEvent::WindowEvent { label, event: WindowEvent::CloseRequested { api, .. }, .. } if label.starts_with("draw-") => {
                api.prevent_close();
                let app = app.clone();
                std::thread::spawn(move || actions::dispatch(&app, Input::Cancel));
            }
            _ => {}
        });
}

fn leave_on_signals(app: AppHandle) -> std::io::Result<()> {
    let asked = showtell_media::process::quit_requests()?;
    std::thread::spawn(move || {
        if asked.recv().is_ok() {
            actions::leave(&app);
        }
    });
    Ok(())
}

/// Apps opened from Finder get a minimal PATH, without Homebrew's ffmpeg.
#[cfg(target_os = "macos")]
fn prepend_homebrew_to_path() {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut dirs: Vec<&str> = ["/opt/homebrew/bin", "/usr/local/bin"].into_iter().filter(|d| !path.split(':').any(|p| p == *d)).collect();
    if !path.is_empty() {
        dirs.push(&path);
    }
    std::env::set_var("PATH", dirs.join(":"));
}
