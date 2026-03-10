use tauri::{
    plugin::{Builder, TauriPlugin},
    AppHandle, Runtime,
};
#[cfg(target_os = "android")]
use tauri::Manager;

#[cfg(target_os = "android")]
use tauri::plugin::PluginHandle;

#[cfg(target_os = "android")]
pub struct ContentResolver<R: Runtime>(PluginHandle<R>);

#[cfg(target_os = "android")]
impl<R: Runtime> ContentResolver<R> {
    pub fn resolve_uri(&self, uri: &str) -> Result<String, tauri::Error> {
        #[derive(serde::Serialize)]
        struct Payload<'a> {
            uri: &'a str,
        }
        #[derive(serde::Deserialize)]
        struct Response {
            path: String,
        }
        self.0
            .run_mobile_plugin::<Response>("resolveContentUri", Payload { uri })
            .map(|r| r.path)
            .map_err(Into::into)
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("chuck-content-resolver")
        .setup(|_app, api| {
            #[cfg(target_os = "android")]
            {
                let handle =
                    api.register_android_plugin("net.kueda.chuck", "ContentResolverPlugin")?;
                _app.manage(ContentResolver(handle));
            }
            // iOS plugin binding requires the Tauri iOS Swift SDK pod and a Swift plugin
            // file exporting @_cdecl("init_plugin_content_resolver"). This is only needed
            // if the file picker returns security-scoped file:// URLs that can't be read
            // directly. Test without it first before adding the Swift plugin infrastructure.
            #[cfg(not(target_os = "android"))]
            let _ = api;
            Ok(())
        })
        .build()
}

/// On Android, copies a content:// URI to a temp file and returns the real path.
/// On iOS, the file picker returns a file:// URL after copying to the app sandbox
/// (fileAccessMode: 'copy'); strip the scheme to get the real path.
/// On other platforms, returns the path unchanged.
pub fn resolve_path<R: Runtime>(app: &AppHandle<R>, path: String) -> String {
    #[cfg(target_os = "android")]
    if path.starts_with("content://") {
        let resolver = app.state::<ContentResolver<R>>();
        match resolver.resolve_uri(&path) {
            Ok(real_path) => return real_path,
            Err(e) => {
                log::error!("Failed to resolve content URI: {e}");
                return path;
            }
        }
    }
    #[cfg(target_os = "ios")]
    if let Some(p) = path.strip_prefix("file://") {
        return p.to_string();
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = app;
    path
}
