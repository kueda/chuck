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

## Background

Chuck primarily grew out of a desire to back up my iNat observations in a standard, portable format like DwC-A, but frankly, a backup isn't that useful if you don't have an easy way to view what's in it, and a viewer has the added potential benefit of providing offline functionality in case you're traveling to places without Internet access and want an iNat-like or GBIF-like reference.
