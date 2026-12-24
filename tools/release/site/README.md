# Website release tools (`tools/release/site/`)

Stage the website for a release on a staging copy, never on `the design mockup` and never live. The site source is
not in git, so these scripts are how a release reaches it. Order: `sync_chrome.py` (in `the design mockup`, with
`SITE_ROOT` and `SITE_VERSION` set), `stage_site.py`, `gen_parts.py`, `manual/`, then, once the packages exist,
`fill_site_downloads.py`.

| File | What it does |
|---|---|
| `mockup_marks.py` | Refuses a website page that still has mockup marks. |
| `stage_site.py` | On a staging copy: the old version becomes the new one in the top pages, `calculators/` and `llms.txt`. The release date becomes `[[date]]`, every size of a release file becomes `[[size:FILE NAME]]`, and the example count changes where a page states it. Prints what it left. |
| `fill_site_downloads.py` | Fills `[[size:...]]` and `[[date]]` from the release folder (`D:/BetterSpice Installer/<version>`), checks every linked file against `SHA256SUMS*.txt` (`--verify` hashes them), copies the signed update feed from `site-update/`, writes `site-downloads.json`. Exit 1 while a placeholder or a problem is left. |
| `test_fill_site_downloads.py` | Unit test: a linked checksum file needs no checksum line, a package missing from the checksums is a problem. |
| `changelog.py` | From `ui/src/shell/whatsnew.ts`: the home section "New in <version>" (its first six items), `changelog.html` with every version and its date, the Changelog link in the menu and footer, and the sitemap entry. Run before `fill_site_downloads.py`. |
| `gen_parts.py` | Writes the 12,000 SPICE model pages (`part/`, `parts/`, `parts.html`) from the catalog, with the version and the model count of the release. `LIVE_LIST` names the live count of that catalog, and only a part that runs live gets the sentence about the live view. Run it again after the catalog freeze. |
| `fixclean.py` | Unit and wording clean-up that `gen_parts.py` applies to the text of a model's fix note. |
| `manual/` | The online manual: `print160.py` and `finish.py` make the web PDF (under 25 MiB), `build_pages.py` writes the manual pages, `h1post.py`, `remap.py`, `repage.py` and `rowcheck.py` keep the links and page numbers right. `manual.css` and `manual.js` are its assets. Set `SITE_ROOT`, `MANUAL_WORK`, `SITE_VERSION` and `BARLOW_BOLD` (Barlow-Bold.ttf). |
