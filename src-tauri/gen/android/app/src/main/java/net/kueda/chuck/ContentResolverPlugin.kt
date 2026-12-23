package net.kueda.chuck

import android.app.Activity
import android.net.Uri
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.FileOutputStream

private class ResolveArgs {
    var uri: String = ""
}

@TauriPlugin
class ContentResolverPlugin(private val activity: Activity) : Plugin(activity) {
    @Command
    fun resolveContentUri(invoke: Invoke) {
        val args = invoke.parseArgs(ResolveArgs::class.java)
        val uri = args.uri.ifEmpty {
            invoke.reject("Missing uri parameter")
            return
        }
        try {
            val contentUri = Uri.parse(uri)
            val inputStream = activity.contentResolver.openInputStream(contentUri) ?: run {
                invoke.reject("ContentResolver returned null for URI: $uri")
                return
            }
            val tempFile = File(activity.cacheDir, "chuck_archive_${System.currentTimeMillis()}.zip")
            FileOutputStream(tempFile).use { out ->
                inputStream.use { it.copyTo(out) }
            }
            val result = JSObject()
            result.put("path", tempFile.absolutePath)
            invoke.resolve(result)
        } catch (e: Exception) {
            invoke.reject("Failed to resolve content URI: ${e.message}")
        }
    }
}
