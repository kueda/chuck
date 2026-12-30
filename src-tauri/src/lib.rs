mod basemap;
mod commands;
pub mod content_resolver;
pub mod db;
pub mod dwca;
pub mod error;
mod photo_cache;
pub mod tile_server;
pub mod search_params;

use std::sync::Mutex;

use chuck_core::auth::AuthCache;
use tauri::image::Image;
#[cfg(desktop)]
use tauri::menu::{AboutMetadata, Menu, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{Emitter, Manager};
#[cfg(any(target_os = "macos", mobile))]
use tauri::RunEvent;

/// Holds the path or URL of a file someone opened with Chuck. It comes from CLI
/// args on Windows and Linux, and from an event everywhere else. The frontend
/// takes it with the `get_opened_file` command on startup, and again whenever it
/// gets a `file-open` event.
struct OpenedFile(Mutex<Option<String>>);

/// Holds a cached ZipArchive for fast photo extraction.
/// Parsing the central directory of a large ZIP is expensive; keeping one open
/// means we only pay that cost once instead of on every photo request.
pub(crate) struct ZipState(pub Mutex<Option<zip::ZipArchive<std::fs::File>>>);

/// The native menu item for exporting an archive, named after the format of the
/// one that's open
#[cfg(desktop)]
pub(crate) struct ExportArchiveItem(pub tauri::menu::MenuItem<tauri::Wry>);

/// Before iOS 26, web views leave the notch and home indicator out of the
/// page's height even when the page covers them, so it ends too soon
#[cfg(target_os = "ios")]
fn cover_screen(webview: tauri::webview::PlatformWebview) {
    use objc2::{msg_send, runtime::AnyObject};
    // UIScrollViewContentInsetAdjustmentNever
    const NEVER: isize = 2;
    // Safe because with_webview calls this on the main thread with a WKWebView
    unsafe {
        let webview = webview.inner() as *mut AnyObject;
        let scroll_view: *mut AnyObject = msg_send![webview, scrollView];
        let _: () = msg_send![scroll_view, setContentInsetAdjustmentBehavior: NEVER];
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Check CLI args for a file path (Windows/Linux file association)
    let opened_file = std::env::args()
        .nth(1)
        .filter(|arg| arg.to_lowercase().ends_with(".zip"));

    tauri::Builder::default()
        // The system can ask to open a file before setup runs
        .manage(OpenedFile(Mutex::new(opened_file)))
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Debug)
                .level_for("mvt", log::LevelFilter::Info)
                .level_for("h2", log::LevelFilter::Warn)
                .level_for("hyper", log::LevelFilter::Warn)
                .level_for("reqwest", log::LevelFilter::Warn)
                .level_for("rustls", log::LevelFilter::Warn)
                .targets([
                    tauri_plugin_log::Target::new(
                        tauri_plugin_log::TargetKind::LogDir {
                            file_name: Some("chuck".to_string()),
                        }
                    ),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Webview)
                        .filter(|meta| meta.level() <= log::Level::Info),
                ])
                .build()
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(crate::tile_server::init())
        .plugin(crate::basemap::init())
        .plugin(crate::content_resolver::init())
        .invoke_handler(tauri::generate_handler![
            commands::archive::open_archive,
            commands::archive::get_opened_file,
            commands::archive::current_archive,
            commands::archive::search,
            commands::archive::get_autocomplete_suggestions,
            commands::archive::get_occurrence,
            commands::archive::get_photo,
            commands::archive::aggregate_by_field,
            commands::archive::get_archive_metadata,
            commands::archive::save_text_file,
            commands::inat_download::get_observation_count,
            commands::inat_download::estimate_media_count,
            commands::inat_download::generate_inat_archive,
            commands::inat_download::cancel_inat_archive,
            commands::inat_download::parse_inat_url,
            commands::inat_download::read_chuck_archive_info,
            commands::inat_download::get_update_observation_count,
            commands::inat_download::update_inat_archive,
            commands::inat_auth::inat_authenticate,
            commands::inat_auth::inat_get_auth_status,
            commands::inat_auth::inat_sign_out,
            commands::inat_auth::inat_get_jwt,
            commands::export::export_csv,
            commands::export::export_kml,
            commands::export::export_archive,
            commands::export::export_groups_csv,
            basemap::commands::list_basemaps,
            basemap::commands::download_basemap,
            basemap::commands::download_regional_basemap,
            basemap::commands::estimate_regional_size,
            basemap::commands::cancel_basemap_download,
            basemap::commands::delete_basemap,
            basemap::commands::reverse_geocode,
        ])
        .setup(|app| {
            #[cfg(mobile)]
            app.handle().plugin(tauri_plugin_geolocation::init())?;

            #[cfg(target_os = "ios")]
            if let Some(window) = app.get_webview_window("main") {
                window.with_webview(cover_screen)?;
            }

            // Initialize auth cache (lazy - won't access keychain until first use)
            app.manage(AuthCache::new());

            // Initialize zip state (populated on first archive open or photo request)
            app.manage(ZipState(Mutex::new(None)));

            #[cfg(desktop)]
            {
            let open_item = MenuItemBuilder::with_id("open", "Open...")
                .accelerator("CmdOrCtrl+O")
                .build(app)?;

            let export_csv_item = MenuItemBuilder::with_id("export-csv", "CSV...").build(app)?;
            let export_kml_item = MenuItemBuilder::with_id("export-kml", "KML...").build(app)?;
            let export_archive_item =
                MenuItemBuilder::with_id("export-archive", "DarwinCore Archive...").build(app)?;
            app.manage(ExportArchiveItem(export_archive_item.clone()));
            let export_submenu = SubmenuBuilder::new(app, "Export occurrences")
                .item(&export_csv_item)
                .item(&export_kml_item)
                .item(&export_archive_item)
                .build()?;

            let download_item = MenuItemBuilder::with_id(
                "download-from-inaturalist",
                "Download from iNaturalist"
            ).build(app)?;

            let basemap_item = MenuItemBuilder::with_id(
                "download-basemap",
                "Download Offline Basemap\u{2026}",
            )
            .build(app)?;

            let metadata_item = MenuItemBuilder::with_id(
                "show-metadata",
                "Show Archive Metadata",
            )
            .accelerator("CmdOrCtrl+I")
            .build(app)?;

            let logs_item = MenuItemBuilder::with_id("show-logs", "Show Logs")
                .accelerator("CmdOrCtrl+Shift+L")
                .build(app)?;

            // Get the existing menu or create one for the main window (needed for Windows/Linux)
            let menu = match app.menu() {
                Some(m) => m,
                None => {
                    let m = Menu::default(app.handle())?;
                    // On Windows/Linux there's no app-level menu, so set it on the main window only
                    if let Some(window) = app.get_webview_window("main") {
                        window.set_menu(m.clone())?;
                    }
                    m
                }
            };

            // Replace the default "About chuck-app" with "About Chuck"
            if let Some(first_item) = menu.items()?.first()
                && let Some(app_submenu) = first_item.as_submenu() {
                    for sub_item in app_submenu.items()? {
                        if let Some(predefined) = sub_item.as_predefined_menuitem()
                            && let Ok(text) = predefined.text()
                            && text.starts_with("About")
                        {
                            app_submenu.remove(predefined)?;
                            let about = PredefinedMenuItem::about(
                                app.handle(),
                                Some("About Chuck"),
                                Some(AboutMetadata {
                                    name: Some("Chuck".into()),
                                    version: Some(
                                        app.package_info().version.to_string()
                                    ),
                                    license: Some("MIT".into()),
                                    website: Some(
                                        "https://github.com/kueda/chuck".into()
                                    ),
                                    website_label: Some(
                                        "GitHub".into()
                                    ),
                                    icon: Image::from_bytes(include_bytes!("../icons/icon.png")).ok(),
                                    ..Default::default()
                                }),
                            )?;
                            app_submenu.prepend(&about)?;
                            break;
                        }
                    }
                }

            // Get or create File submenu and add Open item
            let mut file_submenu_exists = false;
            for item in menu.items()? {
                if let Some(submenu) = item.as_submenu()
                    && let Ok(text) = submenu.text()
                    && text == "File"
                {
                    submenu.prepend(&open_item)?;
                    submenu.append(&export_submenu)?;
                    file_submenu_exists = true;
                    break;
                }
            }

            // If File submenu doesn't exist, create it
            if !file_submenu_exists {
                let file_submenu = SubmenuBuilder::new(app, "File")
                    .item(&open_item)
                    .item(&export_submenu)
                    .build()?;
                menu.insert(&file_submenu, 0)?;
            }

            // Create Tools submenu if it doesn't exist, or add to existing
            let mut tools_submenu_exists = false;
            for item in menu.items()? {
                if let Some(submenu) = item.as_submenu()
                    && let Ok(text) = submenu.text()
                        && text == "Tools" {
                            submenu.append(&download_item)?;
                            submenu.append(&basemap_item)?;
                            tools_submenu_exists = true;
                            break;
                        }
            }

            // If Tools submenu doesn't exist, create it
            if !tools_submenu_exists {
                let tools_submenu = SubmenuBuilder::new(app, "Tools")
                    .item(&download_item)
                    .item(&basemap_item)
                    .build()?;
                menu.append(&tools_submenu)?;
            }

            // Get or create View submenu
            let mut view_submenu_exists = false;
            for item in menu.items()? {
                if let Some(submenu) = item.as_submenu()
                    && let Ok(text) = submenu.text()
                        && text == "View" {
                            submenu.append(&metadata_item)?;
                            submenu.append(&logs_item)?;
                            view_submenu_exists = true;
                            break;
                        }
            }

            // If View submenu doesn't exist, create it
            if !view_submenu_exists {
                let view_submenu = SubmenuBuilder::new(app, "View")
                    .item(&metadata_item)
                    .item(&logs_item)
                    .build()?;
                menu.append(&view_submenu)?;
            }

            // Remove empty submenus (e.g. Help on macOS)
            for item in menu.items()? {
                if let Some(submenu) = item.as_submenu()
                    && (
                        // Remove empty submenus
                        submenu.items()?.is_empty()
                        // Remove Window menu on Linux, which Tauri thinks exists but it doesn't
                        || cfg!(target_os = "linux") && submenu.text()? == "Window"
                    )
                {
                    menu.remove(&item)?;
                }
            }

            app.on_menu_event(move |app, event| {
                if event.id() == "open" {
                    app.emit("menu-open", ()).unwrap();
                } else if event.id() == "download-from-inaturalist" {
                    // Open new window for iNat download
                    let window = tauri::WebviewWindowBuilder::new(
                        app,
                        "inat-download",
                        tauri::WebviewUrl::App("inat-download".into())
                    )
                    .title("Download from iNaturalist")
                    .inner_size(700.0, 800.0)
                    .resizable(true)
                    .build();

                    if let Err(e) = window {
                        log::error!("Failed to open iNat download window: {e}");
                    }
                } else if event.id() == "download-basemap" {
                    let window = tauri::WebviewWindowBuilder::new(
                        app,
                        "offline-basemaps",
                        tauri::WebviewUrl::App("offline-basemaps".into())
                    )
                    .title("Offline Basemaps")
                    .inner_size(800.0, 600.0)
                    .resizable(true)
                    .build();

                    if let Err(e) = window {
                        log::error!(
                            "Failed to open offline basemaps window: {e}"
                        );
                    }
                } else if event.id() == "export-csv" {
                    app.emit("menu-export-csv", ()).unwrap();
                } else if event.id() == "export-kml" {
                    app.emit("menu-export-kml", ()).unwrap();
                } else if event.id() == "export-archive" {
                    app.emit("menu-export-archive", ()).unwrap();
                } else if event.id() == "show-logs" {
                    app.emit("menu-show-logs", ()).unwrap();
                } else if event.id() == "show-metadata" {
                    // Open new window for archive metadata
                    let window = tauri::WebviewWindowBuilder::new(
                        app,
                        "metadata",
                        tauri::WebviewUrl::App("metadata".into())
                    )
                    .title("Archive Metadata")
                    .inner_size(1024.0, 680.0)
                    .resizable(true)
                    .build();

                    if let Err(e) = window {
                        log::error!("Failed to open metadata window: {e}");
                    }
                }
            });
            } // end #[cfg(desktop)]

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            #[cfg(any(target_os = "macos", mobile))]
            if let RunEvent::Opened { urls } = _event
                && let Some(url) = urls.first() {
                    // Android has content:// URLs, which open_archive handles
                    let path = match url.to_file_path() {
                        Ok(path) => path.to_string_lossy().to_string(),
                        Err(_) => url.to_string(),
                    };
                    // This can happen before the page is ready to hear about it
                    if let Ok(mut opened_file) = _app.state::<OpenedFile>().0.lock() {
                        *opened_file = Some(path);
                    }
                    let _ = _app.emit("file-open", ());
                }
        });
}
