<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Reader: Compare overlapping articles and see new details"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Reader</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Reader/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Reader/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Reader/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Reader/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#build-a-reading-list">Build a reading list</a> &middot; <a href="#build-locally">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Reader/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Reader keeps a local Windows library of news reports grouped by event. Follow a story across publishers, compare the selected report with earlier ones and inspect the exact passages behind a match. No account or model is required.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Reader/releases/latest/download/Reader-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Reader/releases/latest/download/Reader-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Reader/releases/latest/download/Reader-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Reader/releases/latest/download/Reader-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Reader** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Reader.exe`. Keep `rusty-reader-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Reader.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Reader-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Reader/releases/latest/download/SHA256SUMS.txt) from the same release.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

From Hub or a shortcut, `Reader.exe --handoff "C:\Example\input"` routes local
paths through the same import flow at startup. Use supported input types only.

## Build a reading list

1. **Import files** or drop UTF-8 RSS/Atom (`.rss`, `.atom`, `.xml`, `.rdf`), plain text (`.txt`, `.md`) or saved HTML (`.html`, `.htm`). **Paste report** also accepts a publisher, an optional headline and an optional date. Review the selection and any errors before adding it.
2. Choose an event or search its reports, sources and titles. **Save** keeps it under **Saved**. The report picker runs from oldest to newest; dates are UTC. Missing dates use import time, with import order breaking ties.
3. In **What’s new**, the first report is the baseline. **New** means no matching earlier passage in this event. **Repeated** means similar wording with the same number and negation cues. **Changes** flags similar passages whose digits or negation differ; this can overlap the other filters. Read the earlier excerpt in place or select **Read #…** to inspect the whole report. **Full report** shows the imported text, source and any available article link.
4. **Organize** explains the placement and lets you rename a group, edit a source label, separate a report, move it to another event or merge whole events. Existing reports are not automatically regrouped later. Removing a report affects only Reader's copy. Removing the last report also removes that event.

For plain text, use a short headline followed by a blank line, or a `# ` heading. Otherwise Reader derives a title from the opening sentence. For HTML, Reader prefers `article`, then `main`, then `body`; it extracts text, not layout. Markup is not executed. A feed may supply only a headline or summary. Reader never downloads the linked article.

## Optional public feed refresh

Everything above works offline. Under **Public feeds**, enter the final public HTTPS feed path, check the address and confirm **Download once**. You can save the address during review, then choose **Refresh** and confirm each later request. **Forget** removes the shortcut but keeps the reports and their provenance. A local file import never subscribes you.

Use a public DNS name on port 443, without login details, private tokens, query parameters or a fragment. Reader rejects private/reserved addresses, pins the checked DNS results for the request, does not use a proxy or follow redirects, and sets connection/request timeouts. If a site needs login, a redirect or a query string, import a saved feed instead. Only the confirmed feed is requested; the site sees your IP address and requested path. No library data is sent. There are no background refreshes, remote images or tracking scripts.

## Matching and limitations

- Reader lowercases and stems English words, ignoring common filler words. It compares distinct stems from up to 24 headline terms and 35 terms in the opening 440 characters using Dice overlap (`2 × common / combined counts`). Headlines have twice the weight of the opening. When both dates are known, direct matches must be within seven days.
- A candidate qualifies with an exact two-stem headline or three shared headline stems and 67% overlap. Weaker headline matches need corroboration: two headline stems at 52% and four opening stems at 30%, or one headline stem and five opening stems at 62%. With no headline match, eight opening stems and 80% overlap are required. The strongest candidate wins; ties favor the last imported.
- Identical stories from the same source are skipped on reimport. A changed story with the same source and item ID or link is kept as a separate revision in the matching event. Removing a report does not blacklist it from future imports.
- Lines, sentences and semicolon-separated clauses are compared to earlier reports, one best passage per earlier report. Matching requires equal word-stem sets or at least two shared stems and 78% Dice overlap. Numbers and explicit negative words are checked separately. The comparison examines up to 300 passages per report and 5,000 earlier passages, newest first; a partial result is marked.
- These are **wording matches, not fact checks or proof of independent reporting**. Shared names, syndication, reordered numbers, paraphrases, missing timestamps, partial feeds, unusual HTML, abbreviations and languages other than English may produce mistakes. Check sources and correct groups as needed.
- Limits: 64 files, 400 reports and 12 MiB of extracted text per import; 4 MiB per input, 192 KiB per report, 2,000 reports and 24 MiB of text per library. XML with custom DTDs is not accepted.

The library, including imported text, source information, public feed paths, saved events and corrections, is stored unencrypted in `%LOCALAPPDATA%\Rusty\Reader.WinUI\library.json`. Appearance preferences are alongside it. Close Reader before backing up or restoring this file. Reader does not replace an unreadable library. Original files are never modified.

| Shortcut | Action |
| --- | --- |
| Ctrl+O / Ctrl+N | Import files / paste a report |
| Ctrl+F | Search events |
| Alt+Left / Alt+Right | Older / newer report in the event |
| Ctrl+D | Toggle Saved |
| Ctrl+B | Toggle compact sidebar |
| Esc | Cancel an import preview or dialog |

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Reader.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyReader.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Reader.exe` in the build output. Keep `rusty-reader-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build locally

Use stable Rust for Windows MSVC, Visual Studio C++ Build Tools, Windows SDK, Rustfmt and Clippy. The included `pulse_ui` uses eframe/egui. Cargo manages XML/HTML parsing (`roxmltree`, `scraper`, `ego-tree`), manual HTTPS (`reqwest` with native TLS), text and dates (`regex`, `rust-stemmers`, `unicode-segmentation`, `chrono`), JSON persistence (`serde`, `serde_json`), file dialogs (`rfd`), errors (`anyhow`) and Windows resources (`winresource`). The first build may need internet access to fetch crates.

```powershell
cargo test --locked
cargo clippy --all-targets --locked -- -D warnings
.\release.ps1
```

Tests use fixture articles and do not contact live feeds. The release script builds for the host by default and writes the verified archive to `dist`. For cross-compilation, install the target and corresponding MSVC libraries before using `-Architecture x64` or `-Architecture arm64`.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
