package net.kueda.chuck

import android.app.Activity
import android.net.Uri
import android.provider.OpenableColumns
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.FileOutputStream
import kotlin.concurrent.thread

// Release builds rename or remove the properties of classes without this annotation
@InvokeArg
internal class ResolveArgs {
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
        // Commands run on the main thread, and copying a big file there would freeze the app
        thread { copyToCache(uri, invoke) }
    }

    private fun copyToCache(uri: String, invoke: Invoke) {
        try {
            val contentUri = Uri.parse(uri)
            val inputStream = activity.contentResolver.openInputStream(contentUri) ?: run {
                invoke.reject("ContentResolver returned null for URI: $uri")
                return
            }
            // Chuck moves this file when it opens it, so this only has files it couldn't open
            val tempDir = File(activity.cacheDir, "opened")
            tempDir.deleteRecursively()
            tempDir.mkdirs()
            val tempFile = File(tempDir, displayName(contentUri))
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

    /** Gets the file's name, which Chuck uses to remember preferences for each archive */
    private fun displayName(uri: Uri): String {
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME)
        val name = activity.contentResolver.query(uri, columns, null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
        // Other apps choose this name, so make sure it's safe to use in a path
        return (name ?: "archive.zip").replace(Regex("[^\\p{L}\\p{N} ._-]"), "_").trimStart('.', ' ')
            .ifEmpty { "archive.zip" }
    }
}
