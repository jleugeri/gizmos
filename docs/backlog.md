# Backlog and path forward (after 0.10.0, 2026-12-11)

Released and deployed: gizmos **v0.10.0** (tagged), dpc-gizmos and gizmo-studio pinned to it.
Pushed since the tag (unreleased, CHANGELOG "Unreleased", deployed in the hosted Studio): the
Trace tab's read-only lanes and the preview → tab highlight. The numbered pre-1.0 steps are in
[packages.md](packages.md) (steps 23–31); the big redesigns after 1.0 are in
[after-1.0.md](after-1.0.md).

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

1. **Acceptance again (step 23, M):** step 15's three figures and a DPC one made in the hosted
   Studio from scratch; what's awkward goes to Findings.
2. **Re-publish the blog's DPC figures (S; ask first, public site):** the instances are current;
   run `dpc-gizmos/scripts/publish-blog.sh`, check locally, commit to the blog.
3. **State-machine editor, improved (step 26, M):** from Findings. Known small ones: the preview
   highlight for the controls bar; keys could show their base value instead of "base".
4. **Trace tab lanes → the real timeline (M):** draw the lanes with gizmo-host's timeline
   renderer (read-only) instead of Studio's own drawing, so they look like the preview. First
   step of the trace editor (after-1.0.md §1, step 27).
5. **Open decisions** (packages.md "Later"): type registry, bindings in the manifest, editors
   from uploaded/URL packages. Decide and write down; build only what 1.0 needs.

Then: **1.0**.

## 4. After 1.0: the reworks (after-1.0.md)

Each is L and gets a design note first, agreed before building:

1. **The trace editor** (§1): channels, markers and pauses edited on the Trace tab's timeline
   (from 3.4).
2. **The network editor, split into two generators** (§2; dpc-gizmos).
3. **A gizmo with several views** (§3): which view an editor changes, beyond the tab highlight.
4. **The keyframe editor** (§4; packages.md step 24): each key a slider with stops.

Also later: editors carried by packages (step 28), GPU line frozen (step 29), notes on any SVG
(step 30), pointing at things in Studio (step 31).

## Working rules (from these sessions)

- Work on a `dev` branch; merge into `main` only when the tests and the smoke test pass; push
  only after the user's OK (public repos, Pages deploy).
- Smoke test: `gizmo-studio/scripts/build.sh`, then `gizmo studio --port 4175 &` and
  `node --experimental-websocket scripts/smoke.mjs http://127.0.0.1:4175`. The server serves the
  built `web/studio/smoke.js`: rebuild (or copy from `site/studio/`) after editing it.
- Gallery: `gizmos/scripts/build-gallery.sh` after any engine or instance change.
