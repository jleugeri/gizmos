# Backlog and path forward (after 1.0.0, 2026-12-11)

The one plan: what's next, the way to 1.0, and the reworks after it.

Released and deployed: gizmos **v0.10.0** (tagged), dpc-gizmos and gizmo-studio pinned to it.
Pushed since the tag (unreleased, CHANGELOG "Unreleased", deployed in the hosted Studio): the
Trace tab's read-only lanes and the preview → tab highlight. The numbered pre-1.0 steps are in
[packages.md](packages.md) (steps 23–31); the big redesigns after 1.0 are in section 4 below
(formerly after-1.0.md).

Sizes: S (under an hour), M (a few hours), L (a day or more).

## Where things stand

Done in the 0.9.2 → 0.10.0 sessions (details in CHANGELOG):

- State machine: keys keep their values until a state sets them; Reset, the step slider and
  state jumps are defined (0.9.2).
- Keys as predefined memory: the engine knows the drawing's keys; conditions, captions and
  memory changes read them; Studio's memory panel lists them; a state has one **Sets** table;
  a key set to a memory says "follows memory" (0.10.0).
- Trace player: a new instance starts with an empty trace; timeline marks carry `data-mark`,
  `data-kind`, `data-draggable`.
- Studio: no text selection while dragging; header buttons separated; sidebar under the pane
  below 900 px; the Trace tab shows the trace as lanes; pointing at a preview view lights the
  tab that edits it.
- Smoke test (gizmo-studio): 27 checks, including dragging an input's edge, the lanes, the tab
  highlight, "Reading simulator output" only for a file, keys in the memory panel.

## 1. Now: the user tests the current version

Test the hosted Studio (or `gizmo-studio/scripts/run.sh`) and note findings below. New and not
yet looked at by a person:

- State machine: the memory panel's drawing keys (greyed, "base"), the one Sets table and its
  grouped drop-down, conditions on a picture key, "follows memory". Machines whose states relied
  on keys falling back to the base now keep values (gallery `protocol`/`walkthrough` were
  adapted by setting every key explicitly).
- Trace tab lanes: colours and layout differ from the preview's timeline (Studio's own small
  drawing).
- Preview → tab highlight: drawing → Drawing, timeline → Trace; the controls bar lights nothing
  yet.

### Findings

(empty: add what testing shows, each with a size)

## 2. Next: release 0.10.1 (S)

After the fixes from testing: bump gizmos to 0.10.1 and the instances' version strings (gizmos
`web/instances`, dpc-gizmos `instances`), regenerate, tag, push; pin dpc-gizmos (both locks) and
gizmo-studio (`cargo update` with `.cargo/config.toml` moved aside). **In dpc-gizmos, re-lock
after regenerating**: running its `gizmo` with the patches in place rewrites the lock to local
paths; `grep 'jleugeri/gizmos#' Cargo.lock` must show the pushed rev. Push gizmo-studio's lock
update together with any smoke-test change, or CI runs new checks against old code.

## 3. Before 1.0 (packages.md steps 23–31), in this order

1. **Acceptance again (step 23, M) — moved after 1.0 (released without it, 2026-12-11).** Checked 2026-12-11: the hosted
   Studio (leugering.science/gizmo-studio) loads the latest build. To do, in the hosted Studio,
   from scratch, noting anything awkward under Findings:
   - [ ] `inverter`: a drawing generated from a schematic (Direct input from a schematic).
   - [ ] `inverter-walkthrough`: a state machine stepping through that drawing.
   - [ ] `inverter-trace`: a trace player replaying the ngspice run
     (`cerebellum_hardware/sim/inverter_tb.cir`, its output imported).
   - [ ] a DPC figure: a trace player from a DPC network.
   - [ ] Download the .tar and open it as a page.
   (Needs the `schem` tools if an agent does it; that server did not start on 2026-12-11.)
   Was: step 15's three figures and a DPC one made in the hosted
   Studio from scratch; what's awkward goes to Findings.
2. **Re-publish the blog's DPC figures: done 2026-12-11** (blog commit 258abce, gizmos 0.10.0).
   Was: the instances are current;
   run `dpc-gizmos/scripts/publish-blog.sh`, check locally, commit to the blog.
3. **State-machine editor, improved (step 26, M):** from Findings. Done on `dev`: keys show their base
   value; the controls bar lights the Controls box.
4. **Trace tab lanes → the real timeline (M):** draw the lanes with gizmo-host's timeline
   renderer (read-only) instead of Studio's own drawing, so they look like the preview. First
   step of the trace editor (section 4.1, step 27).
5. **Open decisions** (packages.md "Later"): type registry, bindings in the manifest, editors
   from uploaded/URL packages. Decide and write down; build only what 1.0 needs.

   **Decided 2026-12-11 (accepted as drafted). Built on `dev`:** `CORE_TYPES` in gizmo-package;
   the editor origin check in Studio. Bindings: packages declare none in the manifest today;
   `provides`/`consumes` in `interface` connect them. An override is built when a package needs one.
   - *Type registry.* Core types (`gizmo/…`: `asset`, `form`, `keyed-svg`, …) are listed in
     gizmo-package as constants with one doc line each; a domain type belongs to the package
     crate that defines it, its namespace being the prefix (`player/fsm`, `dpc/network`,
     `schem/…`). Versions: only the major (`@1`); a reader takes the same major, a new major
     is a new type. No ranges before 1.0.
   - *Bindings.* Components infer them from `interface` by default; a manifest declares one
     only to override (rename or narrow). Less to write, and today's packages keep working.
   - *Editors from URL and uploaded packages.* For 1.0: editors load only from Studio's own
     origin and from a URL package on an origin the user allowed once (a dialog naming the
     origin; remembered in the browser). Editors inside an uploaded `.tar` wait for step 28.
4b. **Trace tab on the real timeline: deferred.** Mounting the preview's timeline on the Trace
   tab means waiting for each regeneration and sharing the preview's mounting (one gizmo key,
   blob URLs); Studio's own lanes stay until the trace editor (4.1) is designed.

**1.0.0 released 2026-12-11** (all four repos tagged `v1.0.0`); the acceptance run above is still
to do, and its findings go into 1.0.x.

## 4. After 1.0: the reworks

Four pieces of Studio are good enough for 1.0 but are each due a redesign once 1.0 is out. Each
one is bigger than a fix: it changes how a block is edited or what a package declares. They are
listed here so that nothing done before 1.0 works against them. The smaller items are in
[packages.md](packages.md), under "Later".

### 1. The trace editor

**Now (0.9):** a trace (`player/trace@1`) is edited in one of three ways:

- generated: from a network or a simulator's output file, edited there;
- by dragging, in the page: the player's Playback › Channels says, per channel, whether readers
  may drag an edge, a pulse or the whole channel, and how it looks (bars, arrows, a line at 0);
- held by hand: as JSON, in the Trace tab.

A channel is a signal (analog, digital) or holds times (events, or on/off intervals).

**Wanted:** a real editor for the Trace tab, drawn like the timeline the reader sees:

- channels as lanes: add, remove, reorder, rename, recolor;
- events and intervals added, dragged and deleted by hand; a channel's kind changed (events ↔
  intervals ↔ a sampled signal);
- markers and pause frames;
- each channel's look and drag options shown on its lane, not in a form in the sidebar;
- an imported recording trimmed and resampled here, instead of in the "Reading simulator output"
  form.

It replaces both the JSON box and the Channels form.

### 2. The network editor, split into two generators

**Now:** one `dpc/network@1` block makes both the neuron drawing (`dpc/neuron@1`) and the trace
(`dpc/simulate@1`). The Network tab shows the neuron with tables of inputs, compartments and
synapses below it. So the same network is "the drawing" in one place and "the trace" in another,
and the two are easy to confuse.

**Wanted:** two generators, each with its own editor:

- **The neuron's drawing**, from its morphology: the compartments, how they branch, where the
  synapses sit. It is edited on the drawing itself: drag a branch, add a synapse where you click.
- **The trace**, from the dynamics: the inputs' spike times, thresholds, plateau and PSP
  durations. It is edited on the timeline (item 1), with the simulation run again live.

What they share (the compartments and the lanes' keys) is held once and referenced by both. A
gizmo can then take its drawing from one source and its trace from another, for example a
hand-drawn neuron with a simulated trace.

### 3. A gizmo with several views

**Now:** an editor fills a block, and Studio shows the block's editor as a tab. When a gizmo has
more than one view (the drawing and the timeline; a schematic and its plot), it is not clear
which view an editor fills or changes. "Two views of the same thing" (the neuron in the Network
tab, the lanes in the Trace tab) is explained only by a sentence in the editor's header.

**Wanted:**

- Each view names the blocks it is drawn from, and each editor names the views it changes. The
  manifest says which block feeds which view.
- Studio shows that link: selecting a view highlights the blocks and tabs behind it, and a tab
  says which views it changes.
- An editor can edit one view in place, in the Preview: for example, dragging on the timeline
  while editing the trace.
- Settle what a "view" is for a package: one drawing per block, or several drawings of one block.

### 4. The keyframe editor

**Now:** the Drawing tab lists keys, each with stops; a stop is a table of element-attribute
values typed in by hand (`#seg-a-body fill [0.83, …]`).

**Wanted** (packages.md "Later", item 24):

- each key a slider with stops, edited the way gradients are edited in Inkscape;
- click an element in the drawing to pick which of its properties a stop sets, then set the
  value with a colour picker, a number or a drag;
- see the drawing change while dragging a key's slider;
- copy a stop from one key to another.

Also later: editors carried by packages (step 28), GPU line frozen (step 29), notes on any SVG
(step 30), pointing at things in Studio (step 31).

## Working rules (from these sessions)

- Work on a `dev` branch; merge into `main` only when the tests and the smoke test pass; push
  only after the user's OK (public repos, Pages deploy).
- Smoke test: `gizmo-studio/scripts/build.sh`, then `gizmo studio --port 4175 &` and
  `node --experimental-websocket scripts/smoke.mjs http://127.0.0.1:4175`. The server serves the
  built `web/studio/smoke.js`: rebuild (or copy from `site/studio/`) after editing it.
- Gallery: `gizmos/scripts/build-gallery.sh` after any engine or instance change.
