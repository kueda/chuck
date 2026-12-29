# Chuck
A desktop application for browsing biodiversity occurrences in [DarwinCore Archives](https://en.wikipedia.org/wiki/Darwin_Core_Archive) (DwC-A) and [Darwin Core Data Packages](https://dwc.tdwg.org/dp/) (DwC-DP), with an added option to create either from iNaturalist.

## Features
* view occurrences in DarwinCore Archives with occurrence cores, including tabular, image, and map views
* view occurrences in Darwin Core Data Packages that have an `occurrence` table
* filter occurrences by most of the available fields
* view archive metadata files (eml.xml, metadata.xml, and datapackage.json)
* export filtered occurrences as CSV, KML, or an archive in the format of the original
* create DarwinCore Archives or Data Packages from iNaturalist records, with
  * date filtering
  * user filtering
  * embedded photos
  * authentication so you can include coordinates you have permission to see
  * CLI (e.g. `cargo run -p chuck-cli -- obs --user kueda --d1 2026-01-01 --d2 2026-02-01 --format dwc`, or `--format dwc-dp` for a data package)

### Android and iOS
Mobile builds are for viewing archives in the field. They work offline, including maps if you download a basemap first, and can show where you are on the map, but they can't download from iNaturalist or export.

## Status

Under active development, hoping to get some builds up for testing in early 2026. Still very rough in terms of... well in terms of everything.

Shooting for a 1.0.0 release that views DarwinCore Archives from GBIF, Symbiota, and iNat (via Chuck) and is capable of creating a backup of my (fairly expansive) iNat contributions.

## Tech
Chuck is a [Tauri](https://tauri.app) application where most of the logic is in Rust. Data is stored and queried via [DuckDB](https://duckdb.org/). SvelteKit is used for the front-end along with [Skeleton](https://www.skeleton.dev/) and [Tailwind](https://tailwindcss.com/).

### Setup

If you want to work on Chuck or just build it, you mostly just need working [Rust](https://rust-lang.org/tools/install/) and [NPM](https://docs.npmjs.com/downloading-and-installing-node-js-and-npm) environments. Building looks roughly like this:

```sh
# Install Rust: https://rust-lang.org/tools/install/
# Install Node / NPM: https://docs.npmjs.com/downloading-and-installing-node-js-and-npm
# Clone this repo

# (Optional) Use the right version of node (fnm works well on windows)
nvm use

# Install JS deps
npm i

# Run the test suite, which will also install Rust deps
npm test
# wait a long time while duckdb compiles

# Run a development build w/ debug output
npm run tauri-debug
```

### Mobile setup

Do the setup above first, then install what [Tauri needs for mobile development](https://v2.tauri.app/start/prerequisites/#configure-for-mobile-targets). iOS builds need a Mac with Xcode. Android builds need Android Studio, the SDK and NDK, and the `JAVA_HOME`, `ANDROID_HOME`, and `NDK_HOME` environment variables.

Both also need Tauri's command line tool as a cargo command, with the same minor version as the `tauri` crate in `src-tauri/Cargo.toml`:

```sh
cargo install tauri-cli --version "~2.12.6" --locked
```

The first build for each platform takes several minutes, because DuckDB has to compile again, and adds over 10 GB to `target/`. Only one development build can run at a time, including the desktop one, because they all use port 1420.

#### iOS simulator

```sh
# Run this in this repo so it applies to the version of Rust that Chuck uses
rustup target add aarch64-apple-ios-sim

# List the simulators you have
xcrun simctl list devices available

# Build Chuck and run it in one of them
npm run tauri ios dev "iPhone 17"
```

If Tauri warns that the "Simulator SDK [...] is not installed" and opens Xcode, it hasn't built or installed Chuck yet, even if a simulator opened too. That happens when you don't have a simulator for the same version of iOS as Xcode's SDK. To finish:

1. Leave the command running in the terminal
2. At the top of the Xcode window, check that the scheme is `chuck-app_iOS` and choose a simulator next to it
3. Press the Run button (⌘R)

To skip those steps in future, download the matching simulator with `xcodebuild -downloadPlatform iOS`, which takes several GB.

To open an archive in Chuck, copy it to the simulator first, then choose On My iPhone in the file picker:

```sh
# Use the name or ID of the running simulator
files=$(xcrun simctl get_app_container "iPhone 17" com.apple.DocumentsApp groups |
  awk '/LocalStorage/ {print $2}')
cp archive.zip "$files/File Provider Storage/"
```

You can also drag it from Finder onto the simulator, but not in Xcode 27.0 to 27.2, where Device Hub doesn't support that.

Running Chuck this way can change `src-tauri/gen/apple/chuck-app.xcodeproj`. Don't commit that unless you meant to change the project.

#### Android emulator

```sh
# Run this in this repo so it applies to the version of Rust that Chuck uses.
# On an Intel computer, use x86_64-linux-android
rustup target add aarch64-linux-android

# List the emulators you have. You can create one in Android Studio's Device
# Manager
$ANDROID_HOME/emulator/emulator -list-avds

# Start one, and leave it running
$ANDROID_HOME/emulator/emulator -avd Medium_Phone_API_36.1

# In another terminal, build Chuck and run it in the emulator
npm run tauri android dev

# Copy an archive to the emulator
$ANDROID_HOME/platform-tools/adb push archive.zip /sdcard/Download/
```

To open the archive in Chuck, choose Downloads from the file picker's menu. It won't be listed under Recent.

#### Android phone

1. In Settings > About phone, tap Build number seven times, then turn on USB debugging in Developer options
2. Connect the phone with a USB cable and accept the "Allow USB debugging?" prompt on it
3. Connect the phone to the same Wi-Fi network as your computer. The development app loads its interface from your computer over the network, so if the screen stays blank, check for a VPN, firewall, or guest network in the way

```sh
# Check that the phone is listed as "device" and not "unauthorized"
$ANDROID_HOME/platform-tools/adb devices -l

# Build Chuck and run it on the phone. The app is large, so leave a couple of
# GB free
npm run tauri android dev
```

Copy archives to the phone and open them the same way as in the emulator.

To use Chuck away from your computer, build a standalone APK and install that instead:

```sh
npm run tauri android build -- --debug --apk --target aarch64
$ANDROID_HOME/platform-tools/adb install -r \
  src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
```

## Background

Chuck primarily grew out of a desire to back up my iNat observations in a standard, portable format like DwC-A, but frankly, a backup isn't that useful if you don't have an easy way to view what's in it, and a viewer has the added potential benefit of providing offline functionality in case you're traveling to places without Internet access and want an iNat-like or GBIF-like reference.
