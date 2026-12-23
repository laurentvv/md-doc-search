![md-doc-search banner](assets/header.jpg)

# md-doc-search

**Offline full-text search over version-pinned Markdown documentation — built to ground AI coding agents on the exact docs version they target.**

![Rust](https://img.shields.io/badge/rust-1.85%2B-orange) ![License](https://img.shields.io/badge/license-MIT-blue) ![Platform](https://img.shields.io/badge/platform-windows%20%7C%20linux%20%7C%20macos-lightgrey)

A small dependency-light Rust binary that answers *precise* technical queries (`Boolean Modifier`, `Input is_action_just_pressed`, `Volume Scatter`) against a local Markdown snapshot of the documentation you actually target — in ~40 ms, with no network, no server, and no index to maintain.

## The problem it solves

LLM coding agents hallucinate APIs, and web documentation makes it worse: search results blend every version ever published. When your agent writes code against **Blender 5.3**, **Blender 5.2 LTS** or **Godot 4.8**, it needs *that* version's docs — not a blend of 2022 Stack Overflow answers.

`md-doc-search` turns a documentation snapshot into a deterministic, citation-friendly lookup tool your agent can call from a shell:

```text
$ md-doc-search godot_docs.md "Input is_action_just_pressed" 500
Résultats de recherche pour 'Input is_action_just_pressed' :

--- DÉBUT DE SECTION (Score: 156) ---
### is_action_just_pressed(action: , exact_match: = false) const
> Input
Returns `true` when the user has started pressing the action event...
--- FIN DE SECTION ---
```

Real-world corpora we run daily through this exact binary:

| Corpus | Size | Content | Query time |
|---|---|---|---|
| Blender 5.3 manual | 11 MB | full manual, 3 186 referenced screenshots | ~57 ms |
| Blender 5.2 LTS manual | 10.5 MB | full manual, 3 118 referenced screenshots | ~70 ms |
| Godot 4.8 stable docs | 12.6 MB | 1 636 pages (class reference + tutorials), nav-free crawl, 383 tutorials from the official ePub | ~50 ms |
| Godot 4.7 stable docs | 10.7 MB | 1 076 class pages + 392 tutorials | ~40 ms |
| Roblox Creator docs | 22 MB | 2 280 guide pages via official llms.txt | ~95 ms |
| Roblox Engine API reference | 11.6 MB | 1 194 class pages | ~55 ms |

## Install

```bash
git clone https://github.com/laurentvv/md-doc-search
cd md-doc-search
cargo build --release
# binary: target/release/md-doc-search(.exe)
# or system-wide:
cargo install --path .
```

Requires Rust 1.85+ (edition 2024). Single dependency: `clap` (argument parsing) — no regex engine, no server, no index.

## Usage

```bash
md-doc-search <markdown_file> "<keywords>" [max_tokens] [top_k]
md-doc-search <markdown_file> "<keywords>" --max-tokens 800 --top-k 3
```

| Argument | Default | Description |
|---|---|---|
| `markdown_file` | — | path to any Markdown corpus: a single `.md` file, or a directory whose `.md` pages are searched together (see [Directory corpora](#directory-corpora)) |
| `keywords` | — | query, as a single argument (spaces allowed, **English keywords** for English docs); quotes, brackets and trailing `, ; : ! ? .` around each word are ignored (`"boolean modifier"`, `(merge_threshold)`, `anisotropy?`), name-forming symbols are kept (`Input.is_action_just_pressed`, `C#`, `--force`) |
| `max_tokens` / `--max-tokens` | `8000` | output budget (1 token ≈ 4 chars); sections are truncated to fit |
| `top_k` / `--top-k` | `3` | number of sections returned |

The legacy positional form is kept for existing `SKILL.md` files; flags are recommended for new integrations. Passing the same parameter both ways is an error, and so are non-numeric, zero, or out-of-range values (a `--max-tokens` too large to fit the budget is rejected with exit 2, not wrapped) — nothing is silently replaced by a default. `--max-level <1-6>` sets the deepest heading level that starts a section (default 3), `--help` and `--version` are available, and `--fold-diacritics` matches accented text through its ASCII base (`é` → `e`) for non-English corpora.

A query that starts with `-` (a CLI flag such as `--deploy-hook`) would be read as an option: put the options first and end them with `--`, e.g. `md-doc-search --top-k 3 -- docs/certbot/ "--deploy-hook reload"`.

Exit codes follow `grep` conventions, so agents can react programmatically:

| Code | Meaning |
|---|---|
| `0` | at least one section returned |
| `1` | no section matches the query |
| `2` | error (unreadable corpus, directory without `.md` file, invalid argument) — details on **stderr** |

Try it immediately on the bundled sample:

```bash
md-doc-search examples/demo.md "boolean modifier"
```

### Directory corpora

Documentation mirrored as one Markdown file per page (a crawler output, a static-site export) can be searched in place, without concatenating it first:

```bash
md-doc-search docs/haproxy/ "set server maintenance mode" --top-k 2
```

```text
--- DÉBUT DE SECTION (Score: 63) ---
# disable server {#9.3-disable-server}
> Source: https://docs.haproxy.org/3.4/management.html
> File: management/statistics-and-monitoring/unix-socket-commands/disable-server.md
...
```

- Every `.md` file under the directory is a page (recursive walk; hidden files and folders such as `.git/` are skipped; other extensions are ignored). Pages are read in a deterministic order (relative path).
- Each page is sliced on its own: a page that starts without a heading never inherits the headings of the previous one. IDF weights are computed over the whole directory.
- A leading YAML front matter (`---` … `---`) is stripped from the searchable text; (a page that merely opens with a `---` thematic break is left whole); its `url:` field, when present, is printed as `> Source: <url>` so the agent can cite the canonical page. `> File:` gives the page path relative to the directory, ready to open for more context.
- Files are read as UTF-8; stray invalid bytes (a Latin-1 page) are replaced instead of failing the whole search. A UTF-16 file is an error that names it.
- Measured on real mirrors: 0.3-0.7 s for 2-16 MB directories (67 to 2 447 pages) on Windows, file reading included.

## How ranking works

The corpus is split by a CommonMark-aware line scanner: `#`/`##`/`###` ATX headings **and** Setext underlines (`Title` + `====`/`----`, under a one-line paragraph) start a section; fenced code blocks (```` ``` ````/`~~~`) never emit headings, so a `# comment` inside a Python or Bash block stays body text; the text before the first heading is indexed too; a leading YAML front matter in a single-file corpus is stripped, like in directory pages; `####` and deeper do **not** split sections by default (`--max-level 4`…`6` makes them sections of their own: a `#### Cursor Drag` step inside a long `### Move` section is then returned directly). Each section remembers its heading ancestry — a `### Solver` section under `## Options` inherits the `# Boolean Modifier` page context.

Sections are then scored:

1. **IDF-weighted keywords** — terms rare across the corpus (`boolean`, `anisotropy`) weigh far more than ubiquitous ones (`modifier`, `options`). This alone kills the classic failure where generic "## Options" boilerplate outranks the page you want.
2. **Heading bonuses** — matches in the section's own heading (+15 × weight) and in its ancestor headings (+10 × weight); ×1.4 bonus when *all* query terms appear in the heading chain.
3. **Title-prefix bonus** — an H1/H2 heading that starts with the first keyword and contains every keyword (including CamelCase identifiers: `ResourcePreloader` for "resource preloader") gets +25 × weight, so class pages outrank method signatures that merely cite the term.
4. **Whole-word bonus** — `input` scores higher when it matches the word `input` than when it only matches inside `inputs`.
5. **Exact-phrase bonus** for the full keyword sequence (normalized: case and repeated spaces don't matter; skipped for single-keyword queries).
6. **Coverage factor** — a section matching only part of the query keeps a proportional share of its score, so one repeated term cannot outrank a section covering them all.
7. **Occurrence cap (20)** and **length normalization** — giant sections can't win by being giant. Bare headings (a `## Options` with no body) stay indexed — a word existing *only* on such a heading is still found — but their score is scaled (×0.2) so they don't steal a top-k slot from content sections.
8. **Token budget** — output is capped at `max_tokens` (≈4 chars/token, counted in *characters*, not bytes). Sections get a greedy share of the budget: what short sections leave unused flows to longer ones. Truncation lands on a line boundary (on a word boundary when a paragraph longer than the budget sits on one line) and closes a code fence left open by the cut, with an explicit truncation marker (agents can raise the budget and re-query). The best hit is always shown, at least its heading and the marker; lower-ranked hits that no longer fit are left out.

Directory corpora add page identity (single-file corpora keep the ranking above unchanged):

9. **Page name** — each page is named by its front matter `title` and its relative path (`docs/git-stash`, `configuration/global-section/performance-tuning/maxconn`); a keyword that is a whole word of the name earns a bonus (+10 × weight), so a query naming the command or the part of the docs finds the right page.
10. **File stem** — a page whose file stem (without `.md` nor a man-page suffix such as `.1.en`) *is* the query wins a strong bonus (`allowoverride.md` for `AllowOverride`, `timeout-connect.md` for `timeout connect`: +30 × average weight), and a stem equal to one keyword a smaller one (`journalctl.md` for `journalctl since until`: +10 × weight).
11. **Definition line** — a keyword that starts a body line after list, emphasis or code markup (`**PermitRootLogin**`, `` `ssl_protocols` ``) marks a definition (+5 × weight). These three identity bonuses are added *after* length normalization: a definition buried in a 50 KB man page section still counts.
12. **At most 2 sections per page** in the results, so one long page cannot fill every slot.

Sort is deterministic (score, then document order). Identical sections (same heading and same body once normalized) take a single top-k slot — the first in document order stands for its copies — so verbatim duplicates shipped by mirrors (man-page aliases such as `rlogin.1` = `ssh.1`, `journald.conf.d` = `journald.conf`) cannot fill every result with the same text.

## Grounding your AI agent

The intended deployment is a tiny agent *skill* per corpus: a `SKILL.md` that hard-codes the corpus path, mandates English keywords, and tells the agent how to read the output. Minimal example:

```markdown
---
name: godot-doc-search
description: Search the local Godot 4.8 docs. Use whenever a Godot feature,
  class, method, signal, node or GDScript question comes up.
---
# Godot Doc Search
"C:/GIT/md-doc-search/target/release/md-doc-search.exe" \
  "C:/GIT/md-doc-search/docs/godot/godot_docs_stable_48_clean.md" \
  "<english keywords>" --max-tokens 800

Exit codes: 0 = results (read them), 1 = no match (retry with more precise
identifiers like "ClassName method_name"), 2 = error (see stderr).
Each result block starts with the section heading, then a `> Page > Section`
breadcrumb line giving its context.
```

Notes: prefer the `_clean.md` corpus when it exists (fences repaired, navigation stripped — see [Post-processing & normalization](#2-post-processing--normalization) for measured impact); regenerate after each crawl with `python scripts/fetch_docs.py <corpus>`.

Practices that make it work well in production:

- **Pin the corpus, pin the version** — treat docs like a lockfile: the snapshot lives on disk, dated, and the skill references that exact file.
- **Always query in the corpus language** (usually English), even from non-English conversations.
- **Prefer `ClassName methodName` queries** — with heading-aware scoring, the exact method section comes back first.
- **Keep resolvable references**: keep screenshots on disk next to the corpus and keep canonical URLs as blockquote lines (`> Source: https://...`) so the agent can cite or fetch the original page.

> [!TIP]
> **Recommended Pipeline**: Use **[crawl4ai-mcp-llm](https://github.com/laurentvv/crawl4ai-mcp-llm)** as your crawler to fetch and snapshot live documentation into structured Markdown, then use **`md-doc-search`** for instant (~40 ms), zero-token, offline retrieval.

## Preparing corpora

Any Markdown file works as-is. However, raw documentation crawled from the web or exported from official manuals often contains boilerplate or unindexed formatting that impairs search quality. Here is how real-world corpora are retrieved and prepared step-by-step.

### 1. Sourcing the documentation

There are two primary ways to obtain a full documentation snapshot:

#### Method A: Official Offline Exports (e.g. EPUB via Pandoc)
Projects like Blender publish offline EPUB or HTML archives for each release.
1. Download the versioned EPUB, e.g. `https://docs.blender.org/manual/en/5.3/blender_manual_epub.zip` (Blender wraps the EPUB in a zip).
2. Convert it into a single consolidated Markdown file with media assets extracted locally using [Pandoc](https://pandoc.org/):
   ```bash
   pandoc -f epub -t markdown --extract-media=media53 blender_manual_v530_en.epub -o Blender53Manual.md
   ```
   *Result:* A single ~11 MB Markdown file with all 3,000+ screenshots saved under `media53/` for visual AI citations.

One command does all of it (download, EPUB unwrapping, pandoc conversion, and extraction of every screenshot stored in the EPUB — pandoc alone extracts only AST-referenced media, leaving the raw-HTML `<img>` screenshots dangling):
```bash
python scripts/fetch_docs.py blender --epub https://docs.blender.org/manual/en/5.3/blender_manual_epub.zip --out Blender53Manual.md
```

`--out` names the corpus file and also versions the downloaded EPUB package and the media directory (Blender stores every version's images at the same EPUB-internal paths — a shared `media/` would let a new release overwrite the previous one's screenshots), so parallel version snapshots like `Blender52LTSManual.md` + `media/` and `Blender53Manual.md` + `media53/` never collide. Every Blender version ships under the same `blender_manual_epub.zip` URL basename; without `--out` the legacy 5.2 layout (`media/`) is kept for compatibility.

#### Method B: AI-Driven Web Crawl via [crawl4ai-mcp-llm](https://github.com/laurentvv/crawl4ai-mcp-llm) — *Recommended for online docs*
When documentation is only available online (e.g. Godot, Ansible, frameworks):

Use **[crawl4ai-mcp-llm](https://github.com/laurentvv/crawl4ai-mcp-llm)**, an MCP (Model Context Protocol) server designed specifically to allow AI assistants to crawl websites, bypass anti-bots (Cloudflare, CAPTCHAs via Magic Mode), render client-side SPAs, and extract clean, structured Markdown ready for offline search.

- **Instant execution via `uvx`** (no manual installation required):
  ```bash
  uvx --python 3.13 crawl4ai-mcp-llm
  ```
- **Agent Integration** (Claude Desktop, Cursor, Antigravity, Cline):
  Add to your AI assistant's MCP configuration (`cline_mcp_settings.json` or `claude_desktop_config.json`):
  ```json
  {
    "mcpServers": {
      "crawl": {
        "command": "uvx",
        "args": ["--python", "3.13", "crawl4ai-mcp-llm"]
      }
    }
  }
  ```
- **Workflow**:
  1. Instruct your agent to crawl the targeted version tree (e.g. `https://docs.godotengine.org/en/4.8/` or `https://docs.ansible.com/`).
  2. `crawl4ai-mcp-llm` extracts high-quality Markdown, traverses documentation links, and prepends canonical URLs (`> Source: <url>`).
  3. Concatenate the output into a single version-pinned Markdown file (`godot_docs_stable_48.md`).
  4. Normalize the result: `python scripts/fetch_docs.py godot` — repairs fences broken by crawler truncation and strips the per-page navigation scaffolding (see measured impact in the next section).

#### Method C: Official `llms.txt` Indexes (e.g. Roblox) — *no crawler needed*
When a project publishes an `llms.txt` index of its raw Markdown pages, prefer it over crawling: it is a plain parallel download. Roblox does (`create.roblox.com/docs/llms.txt` for guides, `create.roblox.com/docs/reference/engine/llms.txt` for the Engine API). The bundled script downloads every listed `.md` page in parallel (stdlib only — no crawler, no anti-bot layer), strips frontmatter, concatenates the pages in index order, then normalizes:

```bash
python scripts/fetch_docs.py roblox-docs        # 2 280 guide pages
python scripts/fetch_docs.py roblox-engine      # 1 194 Engine API pages
```

---

### 2. Post-processing & normalization

Raw web crawls contain broken code fences, navigation boilerplate and unindexed formatting that silently corrupt section slicing — the measured impact on real corpora: 62 % of "headings" were code comments inside fences (Godot), and one unclosed fence can swallow every page after it. **`scripts/fetch_docs.py` automates retrieval and normalization**:

```bash
python scripts/fetch_docs.py roblox-docs                                   # fetch via official llms.txt + normalize
python scripts/fetch_docs.py roblox-engine
python scripts/fetch_docs.py blender --epub https://docs.blender.org/manual/en/5.3/blender_manual_epub.zip --out Blender53Manual.md  # download + pandoc + screenshots
python scripts/fetch_docs.py blender --epub https://docs.blender.org/manual/en/5.2/blender_manual_epub.zip  # legacy 5.2 LTS layout (media/)
python scripts/fetch_docs.py godot                                         # normalize the existing crawled corpus
python scripts/fetch_docs.py godot --dry-run                               # stats only
python scripts/fetch_docs.py godot --epub godot-docs-epub-stable.zip       # + recover the pages the crawler could not read
python scripts/fetch_docs.py roblox-docs --input docs/roblox/roblox_docs.md  # normalize without re-fetching
```

It writes `<name>_clean.md` next to the original (never touches it), refuses to write if fences remain unbalanced, and reports before/after statistics.

**Challenge pages**: a site may answer the crawler with a bot challenge (`Just a moment...`, `Enable JavaScript and cookies to continue`) that ends up saved as if it were documentation — 383 of the 1 636 Godot 4.8 pages, all tutorials. The script lists such pages with their URL and drops them from the clean corpus; above 2 % it aborts and leaves the existing clean corpus untouched. Do not try to get around the challenge: Godot publishes an [offline ePub](https://github.com/godotengine/godot-docs#download-for-offline-use) (about 216 MB, rebuilt every Monday), and `--epub` takes the missing pages from it, after checking that it documents the same version.

The normalization rules, measured on the bundled corpora:

| Rule | What it fixes | Measured impact |
|---|---|---|
| **Fence healing** (R1) | fences left open by crawler truncation (`[Content truncated due to length]` markers, page starts, `Copy to clipboard` anchors) — a missing closer inverts open/close roles for everything downstream | Godot: 2 truncation points desynchronized 172 000 lines; 1 590 trapped pages freed, headings visible went 7 664 → 16 238 |
| **Glued-fence repair** (R2) | ```` ``` ```` runs glued mid-line (Roblox table cells, `:```bash` list items) and uncloseable 4-6 backtick openers (` ``````bash `) | Roblox docs: 656 fences repaired, headings visible 958 → 9 065, a tutorial page trapped in a phantom fence released |
| **Scaffolding strip** (R3) | per-page nav menu, breadcrumb, `Copy to clipboard`, `* * *` separators, `User-contributed notes` footers, duplicate suffixed H1 | Godot 4.7 (legacy crawl): ~87 400 lines removed (34 %), ~9 ms faster queries; Godot 4.8 (css_selector crawl, nav-free at source): ~35 000 removed (14 %), breadcrumbs extinct |
| **Signature headings** (R4) | method, constructor, operator and annotation signatures of the class pages left as plain lines by the 4.8 crawl, i.e. one giant `Method Descriptions` section per class | Godot 4.8: 11 463 headings restored; on 120 random `Class method` queries the definition comes first 105 times (3 before), in the top 3 119 times (23 before) |

Manual equivalents (if you process another corpus by hand): strip repeated nav blocks that pollute IDF; convert `# Source: <url>` to `> Source: <url>` blockquotes so links stay citable without creating competing headings. Whether `**method**(` signatures need promoting to `###` depends on the crawl: check before applying it (the Godot 4.8 crawl needs it, see R4).

Relevance regression suite:

```bash
python scripts/relevance_check.py   # 53 assertions across all four corpora
```

## Limitations

- **Full-text, not semantic** — queries need the corpus' vocabulary. That is precisely where agents need grounding (exact identifiers), but for concept-level questions pair it with your agent's general knowledge.
- **Linear scan** — instant up to ~100 MB corpora; beyond that, port the scoring to an indexed engine (e.g. Tantivy).
- Output section markers and truncation messages are in French (the author's language, kept stable for existing skills); content is untouched corpus text, except that a line imitating a section marker is prefixed with `\` (crawled text cannot fake the end of a result), and errors go to stderr in English.
- A `---` glued under several text lines is a separator, not a Setext heading as CommonMark would have it (crawled API pages use it that way).

## Development

```bash
cargo test                                          # 78 unit + integration tests
cargo clippy --all-targets -- -D warnings
cargo fmt --check
python -m unittest discover scripts                 # corpus scripts (challenge pages, ePub conversion, signatures)
python scripts/relevance_check.py                   # relevance suite on local corpora (docs/, gitignored)
python scripts/directory_relevance.py --root <doc-en-ligne root>   # directory corpora: hit@k / MRR
```

`scripts/directory_relevance.py` measures retrieval on directory corpora (the corpora are not shipped: pass their root). It checks that every expected page exists, then reports hit@1/3/5 and MRR@5 per doc set and per query kind (`--show-misses` lists what came back instead; `--set` picks the relevance set). A returned page also counts when its content (front matter excluded) is identical to an expected page, since a verbatim copy returns the same text. Queries are short English keywords, half exact identifiers and half task phrasings; expected pages were chosen from page names (and content) before running the tool on them. Three disjoint sets, by doc set:

| Set | Queries | Doc sets | Role |
|---|---|---|---|
| `scripts/relevance/doc-en-ligne.json` | 84 | Postfix, OpenSSH, fail2ban, Certbot, chrony/logrotate/rsyslog, HAProxy, systemd, nginx, Git, PostgreSQL, Podman | tuning |
| `scripts/relevance/doc-en-ligne-holdout.json` | 69 | Apache httpd, Docker, Ansible, MariaDB, Valkey, nftables, firewalld/SELinux, Python, Bash/coreutils | held-out, then tuning (pooled with the first set) |
| `scripts/relevance/doc-en-ligne-test.json` | 48 | Nagios, Nextcloud, PHP-FPM, PHP, Rust, GLPI, Fedora Server | final test |

Judge a ranking change on these tables, never on single queries (one query is ~1-2 % of a set: below that, differences are noise).

| Version (hit@1 / hit@3 / hit@5, MRR@5) | tuning (84) | held-out (69) | test (48) | all (201) |
|---|---|---|---|---|
| Identical sections deduplicated | 50 / 71 / 77, 0.722 | 45 / 57 / 59, 0.742 | 32 / 43 / 45, 0.781 | 63.2 % / 85.1 % / 90.0 %, 0.743 |
| Page identity + per-page cap | 62 / 74 / 80, 0.816 | 48 / 60 / 61, 0.772 | 34 / 46 / 47, 0.832 | **71.6 % / 89.6 % / 93.5 %, 0.804** |

Identifier queries gain the most (hit@1 51 → 68 of 84); task queries keep their hit@1 (76 of 117) and gain at hit@3/5. The test set was first run once with a candidate that also matched plurals through their singular: 30 / 45 / 47 (hit@1 below the 32 baseline, task queries losing). Dropping that one feature, decided on all three sets, gives the row above, so the test figures are not fully blind. About 80 ms per query on Windows.

There is no hosted CI: run these checks locally before each pull request.

## License

MIT — see [LICENSE](LICENSE). Documentation corpora you search remain under their own licenses (Blender docs: CC-BY; Godot docs: CC-BY) — this repository ships the *tool*, not the corpora.
