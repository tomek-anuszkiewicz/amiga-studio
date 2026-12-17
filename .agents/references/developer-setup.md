# Development Environment and Reference Setup

Use this reference to build the emulator and provision the development and
verification assets your work needs. Run commands from the repository root.
Use PowerShell for commands that invoke PowerShell scripts or use its syntax.
For details on a specific command, use the program's current help and README.
For a map of the project and an overview of what verification covers, see the
[developer overview](../../docs/developers.md) and [testing overview](../../docs/testing.md).

TA role definitions live in `.codex/agents/`. Before reporting that a role is
active, confirm that the runtime loaded it. Under the
[result contract](workflow-contract.md#inputs-and-outputs), specialists send
text and JSON to the main session, which reports to the engineer in plain language.

The result contract requires neither a renderer nor a workflow Python
dependency. If the requested work needs an unavailable tool or dependency,
name it in the report. Install dependencies only if the user has authorized
the installation.

> [!IMPORTANT]
> Before modifying or extending an emulator subsystem, read the
> [architecture overview](../../docs/architecture.md). It explains how the
> emulator models cycle-exact Color Clock phases (`CCK1`/`CCK2`), contention on
> the shared bus and Gary's arbitration. It also explains Big-Endian invariance
> and independent subsystem ownership.
>
> For detailed silicon specifications, register allocations and circuit schematics,
> see [`Obsidian/Amiga/Design/`](../../Obsidian/Amiga/Design).

---


<a id="1-build-run"></a><a id="1-build--run"></a><a id="1-zero-setup-build-execution"></a>
## 1. Build & Run

Use Python 3.11 or later and install Rust through [Rustup](https://rustup.rs).
The ordinary native release uses the Windows MSVC toolchain with link-time
optimization and profile-guided optimization off. The shared-memory browser
build uses Nightly with `rust-src`, the Wasm target and Trunk. Both frontends
run without the documentation database services.
[Native application prerequisites](../../docs/developers.md#native-application)

Install Nextest 0.9.123 or later for ordinary Rust verification and coverage.

```powershell
cargo install --locked cargo-nextest
cargo nextest --version
```

Nextest also publishes [prebuilt binaries](https://nexte.st/docs/installation/pre-built-binaries/).
The verifier runs doctests with Cargo and rustdoc on the native toolchain.
[Verification command reference](../../tools/verify/README.md)

<a id="standalone-native-gui-release"></a>
### Standalone Native GUI (Release)

Build and launch the Windows MSVC release. It includes Game View and Developer
Studio.

```powershell
python tools/app.py native run
```

To build the executable and print its path, run `python tools/app.py native build`.
Pass `--profile dev` to either command for a debug build.
[Native build and launch commands](../../docs/developers.md#native-application)

<a id="webassembly-browser-canvas-trunk"></a>
### WebAssembly Browser Canvas (Trunk)

To run the emulator in a browser with WebAssembly, follow the
[Trunk installation guide](https://trunk-rs.github.io/trunk/guide/getting-started/installation.html)
and use the commands below.

```powershell
# Install Trunk (first-time only):
cargo install --locked trunk

# Install the browser toolchain components:
rustup toolchain install nightly --component rust-src --target wasm32-unknown-unknown

# Build and serve the optimized application with shared-memory settings:
python tools/app.py browser run
```

Open the address printed by the local server. The launcher rebuilds Rust's
standard library with atomic support for shared Wasm memory. The server
sends the isolation headers used by the machine worker.
Run `python tools/app.py browser build` to build the demo under
`.agent/tmp/web-dist` and print its path. To build a game instead, pass its
directory from the native Library. Use `--output` to choose a different site
directory. [Browser build and serve commands](../../docs/developers.md#webassembly-in-a-browser)

---

<a id="2-external-reference-sources-verification-testbeds"></a><a id="2-external-reference-sources--verification-testbeds"></a><a id="3-external-reference-sources-verification-testbeds"></a>
## 2. External Reference Sources & Verification Testbeds

The emulator uses external test suites, hardware measurements and reference
implementations. A hardware capture can establish which signals were observed.
Emulator and FPGA code provide models that developers can compare with those
observations.

- **[Tom Harte SingleStepTests](https://github.com/SingleStepTests/680x0):** Software-generated M68000 instruction reference vectors.
- **[vAmigaTS](https://github.com/dirkwhoffmann/vAmigaTS):** Amiga chipset regression tests and reference captures.
- **[vAmiga](https://github.com/dirkwhoffmann/vAmiga):** C++ reference emulator for chipset behavior and timing.
- **[Amiga Test Kit](https://github.com/keirf/amiga-stuff):** Bootable hardware diagnostics.
- **[Amiga Replacement Project](https://github.com/nonarkitten/amiga_replacement_project):** Work-in-progress Verilog chip reconstructions; its Paula core still calls for verification on real hardware.
- **[MiniMig](https://github.com/cristianoag/minimig):** FPGA Amiga 500 implementation for comparing chipset coordination.
- **[MiniMig-AGA for MiSTer](https://github.com/MiSTer-devel/Minimig-AGA_MiSTer):** Later FPGA core supporting OCS, ECS, and AGA configurations.
- **[Techtravels.org](https://www.techtravels.org/):** Amiga hardware investigations, including logic-analyzer measurements and Paula circuit analysis; distinguish measured pins from inferred internal behavior.

> [!NOTE]
> Use the separate [Graphify datasets](#6-code-structure-relationships-graphify)
> for project and reference navigation, then verify the source definitions.
> Bootstrap creates or refreshes both graphs. Worktree creation copies the
> existing graph directories. When closing a task, refresh the project graph on
> final local `master` after the final tests and review pass and any corrective
> commits are in place.

The test assets amount to ~6.5 GB uncompressed. To keep data of that size out
of Git history, the project stores the assets locally in `ref_src/` and `tools/`.

<a id="pinned-upstream-sources-summary"></a>
### Upstream Sources and Versions

| Repository / Asset | Local Path | Upstream Repository & URL | Bootstrap Selection |
| :--- | :--- | :--- | :--- |
| **Tom Harte SingleStepTests** | `ref_src/SingleStepTests-680x0/` | [SingleStepTests/680x0](https://github.com/SingleStepTests/680x0) | Moving `main` branch, format v1 (`68000/v1/`) |
| **vAmiga C++ Emulator** | `ref_src/vAmiga/` | [dirkwhoffmann/vAmiga](https://github.com/dirkwhoffmann/vAmiga) | **Release v4.5** |
| **vAmiga Test Suite (vAmigaTS)** | `ref_src/vAmigaTS/` | [dirkwhoffmann/vAmigaTS](https://github.com/dirkwhoffmann/vAmigaTS) | Moving `master` branch |
| **Amiga Test Kit** | `tools/AmigaTestKit/AmigaTestKit.adf` | [keirf/amiga-stuff](https://github.com/keirf/amiga-stuff) | **Release v1.21** (`AmigaTestKit.adf`) |
| **MiniMig** | `ref_src/minimig/` | [cristianoag/minimig](https://github.com/cristianoag/minimig) | **`89c2643101860be4caa6ffb275e9bdd7c60d61d2`** |
| **Amiga Replacement Project** | `ref_src/amiga_replacement_project/` | [nonarkitten/amiga_replacement_project](https://github.com/nonarkitten/amiga_replacement_project) | **`143ad5f1b5acae093ea66186e832a8ab4fb1bc0f`** |

Bootstrap checks for at least 124 SingleStepTests suite files. The earlier
vAmigaTS inventory listed 2,077 test directories. If later comparisons depend
on matching the input bytes, include the upstream commit or archive SHA-256
recorded when you acquired the inputs. If neither was recorded, save the
repository-relative paths and SHA-256 hashes of the installed files the test
run uses. Before reusing those results, check the inputs against that record.

Select either FPGA archive individually with `bootstrap_sources.ps1`. Use the
coordinator's `-Sources` switch to provision both. Git ignores these research
references. Each archive has a local `_bootstrap_source.json` that records the
archive hash, upstream revision and the hash of each file. The
[hardware researcher](../../.codex/agents/TA-hardware-researcher.toml) uses the
skill selected by the caller for the source family. For a selected measurement
investigation, the researcher may use web search to consult original
[Techtravels Paula/DMAL measurements](https://www.techtravels.org/2026/08/from-flux-to-filenames-335ms-inside-paula/).
Start such an investigation only when the caller selects it, even if the manuals
leave a question open.
Web pages stay outside the documentation RAG index.

> [!TIP]
> Follow the [test source provisioning instructions](#sources-provisioning-sources)
> to download and unpack these sources with `./tools/bootstrap/bootstrap.ps1 -Sources`.

---

<a id="3-documentation-architecture-reference-literature"></a><a id="3-documentation-architecture--reference-literature"></a><a id="3-ingested-reference-documentation-in-repository"></a><a id="3-ingested-reference-documentation--in-repository"></a><a id="3-technical-reference-documentation-literature"></a><a id="3-technical-reference-documentation--literature"></a>
## 3. Documentation Architecture & Reference Literature

The documentation library under `Obsidian/Amiga/` preserves authoritative
technical material in detail. It keeps project documentation and external
materials in separate categories to limit clone size and respect licensing
boundaries.

<a id="why-documentation-is-critical-human-ai-rag"></a><a id="why-ingested-documentation-is-critical"></a>
### Why Documentation is Critical (Human, AI & RAG)

Developers can open Commodore and Motorola specifications in their IDE or
Obsidian without searching unindexed PDF scans of more than 400 pages or
tracking down defunct sites. Coding agents use the structured Markdown,
circuit diagrams and register tables to implement cycle-exact micro-operations
and check ALU behavior.

The local `amiga-rag` service can search reference manuals and project
documentation together or limit retrieval to hardware references. Use the CLI or
FastMCP's `rag_search` to look up hardware quirks, register behavior or sources
relevant to a proposed architecture change before editing production code. Search
when the available sources leave a question open. Check each result against its
source and assess what the source establishes about the hardware.

<a id="in-repository-specifications-committed-to-git"></a><a id="external-reference-documentation-bootstrapped-git-ignored"></a><a id="ingested-reference-documents-available-in-repository"></a>
### External Reference Documentation (Bootstrapped / Git-Ignored)

Worktree creation copies local manuals from the primary checkout and preserves
files tracked by Git in the target. Initial provisioning uses the documentation
bootstrap described below.

The primary Commodore and Motorola reference manuals are **excluded from Git tracking**
under `.gitignore` to respect copyright and keep multi-gigabyte datasets out of
Git. Use the bootstrap process to download or link these manuals, which are
converted into structured Markdown.

1. **Hardware Reference Manual (Addison-Wesley 2nd Edition, 1989)**
   - **Location:** `Obsidian/Amiga/Reference/Hardware Reference Manual/`
   - **Scope:** Primary reference for Amiga custom chipsets (OCS): Agnus (Copper, Blitter), Denise (Bitplanes, Sprites, Color palette), Paula (Audio DMA, Floppy disk controller), interrupt priority routing, and memory map.
   - The local copy follows only this edition, which was typeset on a Commodore
     Amiga 2500/UX (AMIX). It distinguishes sections for the selected OCS model
     from features of later chips.

2. **A500 A2000 Technical Reference Manual (Commodore-Amiga OEM, 1987)**
   - **Location:** `Obsidian/Amiga/Reference/A500 A2000 Technical Reference Manual/`
   - **Scope:** Official Commodore OEM engineering manual covering bus timing, Gary gate array logic, system motherboard schematics, expansion bus (Zorro), and bridgeboard signals.

3. **M68000 Programmer's Reference Manual (Motorola Rev 1, 1992)**
   - **Location:** `Obsidian/Amiga/Reference/68000 Programmer's Reference Manual/`
   - **Scope:** Authoritative instruction set definitions (68000 core), addressing modes, Condition Code Register (CCR) flag calculations, and execution cycle charts.

4. **M68000 User's Manual (Motorola Rev 8, 1993)**
   - **Location:** `Obsidian/Amiga/Reference/68000 User's Manual/`
   - **Scope:** Cycle-by-cycle bus timing diagrams, bus state phases ($S0$–$S7$), read/write cycles, wait states, bus arbitration signals (`BR`, `BG`, `BGACK`), pinouts, and electrical characteristics.

5. **Instruction Prefetch on the Motorola 68000 Processor (Jorge Cwik / Pasti, 2005)**
   - **Location:** `Obsidian/Amiga/Reference/Instruction Prefetch on the Motorola 68000 Processor.md`
   - **Scope:** Authoritative microarchitectural prefetch queue study (Version 1.3). Establishes the 68000 two-stage `IR` (Instruction Register) and `IRC` (Instruction Register Capture) pipeline model and timing interactions.

6. **DIVU & DIVS Cycle-Accurate Timing Analysis (project analysis based on Jorge Cwik / Pasti routines):**
   - **Location:** `Obsidian/Amiga/Reference/Motorola 68000 DIVU & DIVS Cycle-Accurate Timing Analysis.md`
   - **Scope:** Cycle-exact algorithmic analysis of 68000 non-restoring integer division. Formulates precise cycle calculations compared with software-generated SingleStep reference vectors.

7. **Undocumented Features of OCS, ECS and AGA Chipsets (Kuba Winnicki / Achtung! Amiga, 2002)**
   - **Location:** `Obsidian/Amiga/Reference/Undocumented features of OCS, ECS and AGA chipsets.md`
   - **Scope:** 16-chapter investigation into silicon quirks: Copper hazards, sprite demultiplexing, DMA slot arbitration, UHRES display modes, and video beam timing anomalies.

> [!TIP]
> Follow the [reference documentation provisioning instructions](#archival-documentation-provisioning-documentation)
> to download and convert these materials. Run
> `./tools/bootstrap/bootstrap.ps1 -Documentation` to provision the sources.

---

<a id="4-bootstrapping-overview-toolsbootstrapbootstrapps1"></a><a id="4-bootstrapping-overview--toolsbootstrapbootstrapps1"></a><a id="5-bootstrapping-overview-toolsbootstrapbootstrapps1"></a><a id="5-bootstrapping-overview--toolsbootstrapbootstrapps1"></a><a id="4-external-reference-downloads-provisioning"></a><a id="4-external-reference-downloads--provisioning"></a><a id="4-archival-documentation-reference-downloads"></a><a id="4-archival-documentation--reference-downloads"></a><a id="2-optional-bootstrapping-overview"></a><a id="bootstrapping-overview"></a>
## 4. Bootstrapping & External Reference Provisioning (`tools/bootstrap/bootstrap.ps1`)

The [native and browser builds](#1-build-run) can run without the reference
assets. Provision external test assets when running the M68000 SingleStepTests
suites or comparing emulator output with vAmigaTS reference viewports. Set up
Qdrant for documentation searches or Graphify for cross-repository source
navigation.

The central bootstrapper (`tools/bootstrap/bootstrap.ps1`) coordinates all
provisioning workflows.

<a id="full-development-setup-all"></a><a id="bootstrapper-commands"></a>
### Complete Development Setup (`-All`)

Use `-All` to provision reference assets and development tools in one run. Configure the shared Compose backend in [RAG Setup](#domain-hardware-rag-setup-rag) first. The RAG tier starts the shared service and reports its status. To index documentation through Bootstrap, select `-Rag`.

```powershell
./tools/bootstrap/bootstrap.ps1 -All
```

| Mode | Switch | When Needed | What It Provisions |
| :--- | :--- | :--- | :--- |
| **Full Setup** | `-All` | Provision repository-managed development assets | Runs **Sources**, **Graphify**, **Documentation**, **RAG service and status**, and **Assembler** in order. |
| **Verification Testbeds** | `-Sources` | Provision local test and research references | Downloads external test suites, software-generated M68000 vectors (`SingleStepTests-680x0`), vAmiga/vAmigaTS, Amiga Test Kit, MiniMig, and Amiga Replacement Project |
| **External Reference Scans** | `-Documentation` | External reference scans and manual archives | Downloads original archival PDF scans and OEM technical reference manuals (HRM, TRM, PRM, UM, and technical articles) |
| **Documentation & RAG** | `-Rag` | Index Amiga documentation | Starts the shared RAG service and updates the Amiga scopes in the shared index through `rag_qdrant`. |
| **Code Knowledge Graph** | `-Graphify` | Codebase structural navigation, call hierarchy, and symbol dependency analysis | Creates or refreshes independent project and reference code graphs |

---

### Granular Provisioning Workflows

Run each provisioning phase independently when you need only its assets.

<a id="automated-provisioning-toolsbootstrapbootstrap_sourcesps1"></a><a id="sources-provisioning-sources"></a><a id="reference-sources-lifecycle-steps"></a><a id="automation-lifecycle-steps"></a>
#### 1. Verification Testbeds Provisioning (`-Sources`)

This phase downloads, unpacks, decompresses and validates external test assets
and reference code.

```powershell
./tools/bootstrap/bootstrap.ps1 -Sources
# Or select only the two FPGA repositories:
./tools/bootstrap/bootstrap_sources.ps1 -MiniMig -AmigaReplacementProject
```

##### Automation Lifecycle Steps

When you run `./tools/bootstrap/bootstrap.ps1 -Sources`, the bootstrapper
prepares and checks the reference sources.

1. **Zip Archive Expansion:** Scans `ref_src/SingleStepTests-680x0/` for `.zip` archives and unpacks them into place.
2. **Gzip Decompression:** Scans for `.json.gz` or `.gz` compressed test archives and decompresses them into native `.json` files using .NET `GZipStream` (zero external dependencies).
3. If `68000/` exists, the script creates `68000/v1/` if needed. When
   `68000/v1/` has no `.json` entries, the script moves loose `.json` test
   suites from `68000/` into it.
4. **Presence & Completeness Validation:** Verifies the 124 SingleStep suites, Amiga Test Kit, vAmiga, and vAmigaTS. For the FPGA references, it checks the pinned archive SHA-256 before extraction and verifies the per-file manifest on repeat runs.

> [!TIP]
> Run `./tools/bootstrap/bootstrap_sources.ps1 -List` for a read-only inventory
> of the catalog and local assets. Run the same script with `-Help` to list
> source switches. To run or diagnose provisioning, select the source you need,
> for example `./tools/bootstrap/bootstrap_sources.ps1 -VAmigaTS`. By default,
> the script skips downloading and extracting assets it already recognizes as
> provisioned.

<a id="bootstrapping-raw-archival-sources-toolsbootstrapbootstrap_documentationps1"></a><a id="archival-documentation-provisioning-documentation"></a><a id="upstream-archival-reference-documents"></a><a id="multi-source-fallback-matrix-error-resilience"></a><a id="multi-source-fallback-matrix--error-resilience"></a>
#### 2. Archival Reference Documentation Provisioning (`-Documentation`)

Use this option to provision original PDF scans, OEM technical manuals and
archival web articles when you need to inspect raw schematics or rerun an OCR
pipeline.

The bootstrapper downloads each book to
`Obsidian/Amiga/Reference/<Document_Name>-tmp/`. If you supply a custom
destination, it uses `<Destination>/<Document_Name>-tmp/`. With `-Markdown`,
PDF preparation writes to `<Document_Name>-tmp/pdf-to-markdown/`. See the
[PDF preparation stages](../../tools/bootstrap/pdf-to-markdown/README.md#stages-and-outputs)
and the separate [Book-to-Markdown publication procedure](../../tools/bootstrap/book-to-markdown/README.md#documentation-bootstrap-from-an-accepted-bookjson).
HTML conversion writes to `<Document_Name>-tmp/workspace/html_to_markdown/`.
The `-tmp` directories remain available for inspection and resuming conversion.

Select HTML sources explicitly when using `-Markdown -Publish`. The dispatcher
rejects a selection that includes PDFs. For HTML, `-Publish` copies finished
Markdown and assets to the sibling `<Document_Name>/` directory. That
destination must be absent or an empty directory. Files, hidden entries or
links cause an error before downloads or conversion. The converter checks the
destination again before publishing. The bootstrapper uses the `-tmp` directory
as its source and leaves existing downloads in unsuffixed directories in place.

For direct PDF preparation, use `--workspace` to select the preparation directory.
For direct HTML publication, pass `--publish` to the
[HTML converter](../../tools/bootstrap/html-to-markdown/README.md#quick-start).
The converter derives its workspace from the source path and its publication
destination from the enclosing `<Document_Name>-tmp/` directory.

```powershell
./tools/bootstrap/bootstrap.ps1 -Documentation
# Convert the HTML prefetch article and publish it to its book directory.
./tools/bootstrap/bootstrap_documentation.ps1 -Prefetch -Markdown -Publish
```

<a id="multi-page-web-crawling-engine"></a>
##### Multi-Page Web Crawling Engine
For multi-page web publications, the bootstrapper uses a crawler to download
pages automatically.
- **Kuba Winnicki's *Achtung! Amiga*:** Downloads the root index and all 16 technical subpages (`Copper.html`, `Sprite_Hardware.html`, `Freeing_the_DMA.html`, `More_sprites_in_one_line.html`, `Disappearing_sprites.html`, `UHRES_Display.html`, `Speed_Up_Tricks.html`, `Faster_Chipmem_bus_in_PAL_mode.html`, `Other_Amiga_Native_Hardware.html`, `CD32_Controller.html`, `Battery_Backed_Clock.html`, `Desaturation_Control_Bit.html`, `Video_timings.html`, `Links.html`, `Last_Words.html`, `What_is_this_all_about.html`).
- If the primary live server at `winnicki.net` is unreachable or blocks requests, the crawler automatically switches to the permanent Wayback Machine snapshot mirror.

<a id="processing-raw-documents-into-markdown"></a>
##### Processing Raw Documents into Markdown

The bootstrap converters prepare the initial reference library from raw scans
and downloaded HTML. The [bootstrap instructions](../../tools/bootstrap/AGENTS.md)
cover PDF preparation, HTML conversion and book review, each with its own
entry point.

The converters use the same [conversion client for Codex authentication,
requests and caching](../../tools/bootstrap/conversion/README.md).

Run only the part requested by the user, who assesses the generated content.
Automatic tests follow the
[bootstrap converter scope](../../tools/bootstrap/AGENTS.md#converter-testing).

1. **PDF preparation ([`pdf-to-markdown`](../../tools/bootstrap/pdf-to-markdown/README.md)):** Stage 01 prepares a native/OCR text layer. Stage 02 extracts page images and positioned text. Stages 03–07 prepare ordered objects, tables, crops and callouts. Stage 08 proofreads the retained text. See the program README for current stage commands and outputs.
2. **Book review ([`book-to-markdown`](../../tools/bootstrap/book-to-markdown/README.md)):** Review prepared pages, roles and source selections. Accepted recipes support [documentation reconstruction](../../tools/bootstrap/book-to-markdown/README.md#documentation-bootstrap-from-an-accepted-bookjson); local editor acceptance alone does not validate the reconstructed publication.
3. **HTML conversion ([`html-to-markdown`](../../tools/bootstrap/html-to-markdown/README.md)):** Convert downloaded HTML files or crawls into Markdown and referenced assets. Its prompt owns transcription instructions.

The dispatcher is [`bootstrap_documentation.ps1`](../../tools/bootstrap/bootstrap_documentation.ps1). Authenticate with `codex login` before model-backed conversion; install dependencies from each program's requirements file.

<a id="domain-hardware-rag-setup-rag"></a>
#### 3. Domain Hardware RAG Setup (`-Rag`)

Use a [qdrant-rag checkout with Compose support](https://github.com/tomek-anuszkiewicz/qdrant-rag#compose-managed-rag-service) with Docker Desktop available. Follow the backend's setup and cutover instructions to keep the existing Qdrant project, collection, canonical index state and client settings. Configure the service with the authorized Amiga checkout as its read-only source root.

Put the CLI launcher from that checkout on `PATH`. Configure Compose mode, the shared service endpoint and credentials in the backend's client configuration. The read-only `rag_qdrant service mode` command should print `compose`. Run the status check from the Amiga repository root.

```powershell
$RagRepo = "<path-to-shared-qdrant-rag-checkout>"
$env:PATH = "$RagRepo\rag-qdrant\bin;$env:PATH"
rag_qdrant service mode
./tools/bootstrap/bootstrap_rag.ps1 -CheckOnly
```

The check confirms Compose mode, asks the CLI to start the shared RAG service
and reports its status after startup succeeds. When the user asks to index
documentation, set `RAG_INDEX_JSON` to the canonical host path configured by the
shared backend. After documentation validation, run
`./tools/bootstrap/bootstrap.ps1 -Rag` or
`./tools/bootstrap/bootstrap_rag.ps1 -Index` from the Amiga checkout. See
[Chapter 5](#5-domain-hardware-knowledge-local-vector-rag-amiga-rag) for the source
scopes and indexing workflow.

<a id="code-knowledge-graph-setup-graphify"></a>
#### 4. Code Knowledge Graph Setup (`-Graphify`)

This command creates or refreshes both independent code graphs.

```powershell
./tools/bootstrap/bootstrap.ps1 -Graphify
```

A separate host-agent procedure extracts relationships from project documents.
For how to select files, refresh the reference graph manually or query either
graph, see [Chapter 6](#6-code-structure-relationships-graphify).
The [tool README](../../tools/graphify/README.md) explains how those commands
work.

---

<a id="6-domain-hardware-knowledge-local-vector-rag-amiga-rag"></a><a id="6-domain-hardware-knowledge--local-vector-rag-amiga-rag"></a><a id="5-domain-hardware-knowledge-local-vector-rag-amiga-rag"></a><a id="5-domain-hardware-knowledge--local-vector-rag-amiga-rag"></a><a id="a-domain-hardware-knowledge-local-vector-rag-amiga-rag"></a>
## 5. Domain Hardware Knowledge: Local Vector RAG (`amiga-rag`)
- **Local index** runs in the Qdrant `projects_docs` collection at
  `http://localhost:6333` and uses local FastEmbed (`BAAI/bge-small-en-v1.5`)
  without cloud API keys. The `amiga` tag covers `docs/`, Design notes and
  hardware Reference material under `Obsidian/Amiga/`. The `devnotes` tag covers
  developer notes maintained and indexed by their owning project.
- **Incremental indexing** requires explicit user authorization. The CLI
  tracks SHA-256 hashes in the shared state file named by `RAG_INDEX_JSON` to
  identify changed files. A successful run can skip unchanged documents and
  leave the index as it was. Index only Amiga documents from this checkout.
  Follow [TA-RAG-index-amiga](../skills/TA-RAG-index-amiga/SKILL.md) for the
  accepted source scopes, shared state, commands and validation.
- **Query Tools & FastMCP:**
  - Start with the configured adapter or the `rag_qdrant` CLI. When retrieval
    is unavailable or too broad, inspect the local sources for the selected
    family and report any question the available sources leave open. Follow the
    [rules for citing hardware sources](../skills/TA-Hardware-research/references/hardware-sources.md).
  - To search hardware Reference material alone, call the MCP tool
    `rag_search_reference(query="<topic>")`. To search the mixed Amiga source,
    use `rag_search(query="<topic>", sources=["amiga"])` or the CLI examples
    below. Pass `sources=["amiga", "devnotes"]` to search both sources. Check
    the returned file path to identify the source of each result.
  - Search the Amiga source for a hardware topic:
    ```powershell
    rag_qdrant search "Agnus blitter line mode minterm" --source amiga --limit 5 --json
    ```
  - Search the Amiga source for a Design topic:
    ```powershell
    rag_qdrant search "Color Clock CCK phases memory bus wait states" --source amiga --limit 5 --json
    ```
  - Check database status and document/source counts:
    ```powershell
    rag_qdrant --status --json
    rag_qdrant --list-sources --json
    ```

---

<a id="7-code-structure-relationships-graphify"></a><a id="7-code-structure--relationships-graphify"></a><a id="6-code-structure-relationships-graphify"></a><a id="6-code-structure--relationships-graphify"></a><a id="b-code-structure-relationships-ast-knowledge-graph-graphify"></a>
## 6. Code Structure & Relationships: Graphify
- **Datasets** — `project` stores supported project code and package manifests in `graphify-out/graph.json`. It honors Git exclusions and excludes imported sources.
  The project scan excludes Markdown files, including those beside source code.
  `reference` stores supported code throughout `ref_src/` in `ref_src/graphify-out/graph.json`, with Git exclusions disabled and Graphify exclusions retained. Graphify skips JSON vectors, generated data and vAmigaTS assembly during the reference scan. Parser errors can leave partial symbols.
- **Build or refresh:** `./tools/bootstrap/bootstrap.ps1 -Graphify` and the Graphify
  stage of `-All` create or refresh both graphs. When closing a task, refresh the
  project graph on final local `master` after the final tests and review pass and any
  corrective commits are in place. To refresh the reference graph manually, run
  `python tools/graphify/refresh.py --graph reference`. Keep the repository's
  graph skills when installing or upgrading Graphify. Search documentation in
  Obsidian or the Amiga RAG.
- **Queries:** Use the read-only repository entry point with an explicit native graph selector, such as `python tools/graphify/read.py query "Cpu BusResult" --graph graphify-out/graph.json` or `python tools/graphify/read.py explain "Paula" --graph ref_src/graphify-out/graph.json`. The same `--graph` selection applies to `path`. Compare graphs separately and verify source definitions; reference paths resolve under `ref_src/`.
- **Optional filtering:** `python tools/graphify/query.py "Paula" --graph reference --scope minimig` filters nodes and edges before traversal using a disposable view under `.agent/tmp/`. Scopes are directories within the selected root. Missing graphs are reported without substitution or automatic builds. See the [tool README](../../tools/graphify/README.md) for roots, creation, caching and freshness.

---
