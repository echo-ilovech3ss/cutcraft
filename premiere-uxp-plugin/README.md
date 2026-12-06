# CutCraft Bridge — Adobe Premiere Pro UXP Plugin

Manifest v5 UXP panel for Adobe Premiere Pro 2025/2026 (`minVersion: 25.1.0`) that connects directly to the CutCraft Rust Engine (`ws://127.0.0.1:8420/ws/premiere`) for 1-click timeline & caption imports.

## Prerequisites

- Adobe Premiere Pro **25.1.0** or later (2025 / 2026)
- **Adobe UXP Developer Tool** (install via Adobe Creative Cloud Desktop)
- CutCraft Rust backend running locally on `http://127.0.0.1:8420`

## Step-by-Step Installation (Adobe UXP Developer Tool)

1. **Open Premiere Pro 2025/2026** and open (or create) a project.
2. **Launch Adobe UXP Developer Tool** (UDT).
3. Click **Add Plugin** in UDT and select:
   ```
   premiere-uxp-plugin/manifest.json
   ```
4. Locate **CutCraft Bridge** in the UDT plugin list, click the **`•••`** menu, and choose **Load** (or **Load & Watch** during development).
5. In Premiere Pro, open the panel via **Window → Extensions → CutCraft Bridge** (if it does not appear automatically).
6. Verify the status badge in the panel turns green (**Connected**) and the **Premiere Bridge** pill in the CutCraft web app displays `1 panel connected`.

## Usage

1. Run any skill in the CutCraft web UI (e.g. `/reel-recreate`, `/smart-clean`, `/craftee-flims`).
2. When the job completes, click **Send to Premiere Pro** in the Export Bar.
3. The UXP panel receives the `IMPORT_TIMELINE` command and imports the generated `.xml` sequence (and `.srt` captions, if present) directly into your active project's root bin.

## Troubleshooting

- **Panel stays Offline**: Confirm the CutCraft Rust Engine is running on `127.0.0.1:8420` and click **Reconnect** in the panel.
- **Import fails with "No active Premiere Pro project"**: Ensure a project is open in Premiere Pro before clicking **Send to Premiere Pro**.
- **Fallback import**: You can always use **Download Premiere XML (`.xml`)** in the CutCraft web UI and import via `File → Import...` in Premiere Pro.
