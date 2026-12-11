# Backlog and next work plan (after 0.9.1, 2026-12-11)

Released: gizmos v0.9.1; cmos-gizmos, dpc-gizmos and gizmo-studio v0.9.0. The redesigns after 1.0
are in [after-1.0.md](after-1.0.md). The numbered pre-1.0 steps are in
[packages.md](packages.md).

Each item names its files, what done looks like, and a rough size: S (under an hour), M (a few
hours), L (a day or more).

## A. Next: bugs and small fixes (one session)

Done 2026-12-11 (uncommitted): fixes 1–4 and item 9, with tests. The step slider shows the base
plus every step's keys up to the chosen one; a state jump keeps the picture and applies the
state's keys. The `protocol`/`walkthrough` states now set every key explicitly (0 where they
used to fall back to the base), so they look as before. Studio's FSM editor has no per-state
drawing preview to change. Studio smoke test: 24 passed. Item 7 checked: the v0.9.0 Pages deploy succeeded. Item 10
done (sidebar under the pane below 900 px). Item 11 half done: gizmo-studio's smoke test checks
that "Reading simulator output" shows only for a trace read from a file; the interval-edge drag
check is done too (timeline marks carry `data-mark`; smoke test 25/25).

1. **The state machine forgets picture keys (bug, M).** Entering a state shows only that
   state's own values: `FsmGizmo::enter` → `go_to_state` sets the target picture to the state's
   `set` alone, so every key the state does not set falls back to the drawing's base. Memory
   variables are kept. This goes against the extended-FSM idea: a key should keep its value
   until a state sets it.
   - Change: the target picture is the picture before entering, with the state's keys applied
     on top (absolute and relative). The starting picture is the base plus the initial state.
   - Check what Reset, the step slider (`sequence`) and jumping to a state do. A jump should go
     to the picture along the path, or the base plus that state; decide and document which.
   - Studio's state panel: the drawing preview of a selected state shows the same thing.
   - Tests in `crates/gizmo-player/src/fsm.rs`: a circle of three states where only one sets
     `x`, and `x` survives the other two. The traffic-light example and the gallery's
     `protocol`/`walkthrough` figures must still look right; regenerate them.
   - CHANGELOG: this changes behaviour (no backwards compatibility needed).
2. **Header link text runs together (S).** On the Network tab, `whereFrom` in
   `web/studio/app.js` puts several "Edit the … by hand" buttons side by side with no
   separator, so it reads "Edit the Drawing by handEdit the Trace by hand". Join them with
   " · " or ", ", and check it with two generated blocks.
3. **No accidental text selection while dragging (S).** Set `user-select: none` on the
   preview's draggable parts: the timeline svg, keyed-svg drag targets, the controls bar's
   sliders, and the FSM graph (which already has it). Also on Studio's tab bar, the instance
   chips and the controls list's drag handles. While a drag is under way, put a class on
   `<body>` that disables selection. Files: `web/gizmo.css`, `web/gizmo-host.js` (pointerdown
   on timeline and svg views), `web/studio/studio.css`.
4. **A new trace player previews straight away (S).** The `/trace` block gets a start value:
   a minimal trace (`t_min 0`, `t_max 1`, no channels). An empty new instance then shows a
   preview (an empty timeline) instead of problems. Files:
   `crates/gizmo-player/src/package.rs` (trace player blocks), test as for the FSM's empty
   start. The smoke test's "empty instance" check may need adjusting.

## B. Then: memory and picture keys as one thing (M–L, design first)

5. **Keys as predefined memory.** Picture keys (the drawing's keys) and memories are both named
   numbers a state sets with `=`, `+=` and so on, and the code already handles both through
   `set`. Make that visible:
   - The memory panel lists the drawing's keys too, as predefined memories (marked as from the
     drawing, start value = the base, not renamable or deletable). Own memories follow.
   - The state panel has one "Sets" table for both, instead of "Sets in the picture" plus
     "Changes memory".
   - Conditions and captions may read picture keys like memories (the runtime: `Vars` gets the
     picture values, or a shared namespace).
   - Decide: may a key be bound to a memory (it already can: live bindings), and does it then
     still appear twice?
   This builds on fix 1 (keys keep their values, like memories).

   **Progress (2026-12-11, unreleased):** the runtime part is done. `FsmGizmo::scope()` gives
   conditions, captions and memory right-hand sides the picture keys (`carried()`, where the
   picture is heading) plus memories; a memory wins on a name clash. The config check lets an
   `if` read any key some state sets. Test: `conditions_and_captions_read_picture_keys`.

   **Built (2026-12-11, unreleased), as designed below; smoke test 24/24.** A key that
   follows a memory shows “follows memory” beside its value in Sets.

   **Design:**
   - *Which keys:* the drawing's keys (from `views/<slot>/keyframes.json`, as the FSM editor
     already reads them), not only those a state sets. The runtime then needs the drawing's
     key list too, so that an `if` can read a key no state sets (its base value). Proposal:
     the fsm package passes the key names and base values from the drawing into the engine
     config (`keys: {name: base}`), and `carried()` starts from them instead of empty.
   - *Memory panel:* the drawing's keys first, greyed "from the drawing", start value = base,
     no rename/delete; own memories below. A memory with a key's name is refused.
   - *State panel:* one "Sets" table. The name drop-down lists keys and memories (grouped);
     the value field takes a number or a memory (as now). Rows keep the `set` format, so no
     data change: the runtime already splits by whether the name is a memory.
   - *Condition drop-downs and caption hints* list keys after memories.
   - *Bound keys* (`key = memory`): shown once, in Sets, as "follows memory m"; the key is not
     listed again as a memory. Conditions read the bound key's current value.

## C. Housekeeping (S each)

6. **Commit `gizmo-studio/scripts/run.sh` and the README fix** (done and tested; uncommitted).
7. **Check gizmo-studio's Pages deploy** for the v0.9.0 push (CI builds, smoke-tests, deploys).
9. **Gallery warning:** `web/instances/cmos-trace` shows `time_readout`, which no control
   provides. Remove it or add the readout.
10. **Narrow Studio:** below ~900 px the FSM graph is squeezed beside the sidebar. Stack the
    sidebar under the pane, or let it collapse.
11. **Smoke test for the new trace options:** drag an interval's edge in the preview; the
    "Reading simulator output" panel shows only when the trace is read from a file.

## Later

- **Re-publish the blog's DPC figures** (was item 8; moved later on 2026-12-11). The four
  instances in dpc-gizmos are already regenerated for trace-player 0.9.2. Run
  `dpc-gizmos/scripts/publish-blog.sh`, check them locally, then commit (ask first: it is a
  public site).

## D. Larger, before 1.0 (from packages.md "Later" and this release)

- The trace editor's first step: the Trace tab shows the timeline with lanes (read-only),
  above the JSON, so a held trace is visible (after-1.0.md, item 1, starts here).
- Studio: which view an editor changes (after-1.0.md, item 3): the minimum before 1.0 is the
  header sentence (done) plus a highlight of the tab behind a preview view.
  Plan: each preview view's panel gets `data-block` (its block: drawing `/views/schema`,
  timeline `/trace`, graph `/engine`); on pointerenter the matching tab gets a class
  (`ps-tab-hint`), removed on leave. Smoke check: hover the drawing, the Drawing tab lights.
- Done 2026-12-11 (unreleased): both section D items below; smoke test 27/27.
- Trace tab timeline plan: in `openBlock` (web/studio/app.js), for `/trace` mount a trace player
  with only its timeline view above the JSON (no drag/scrub/pan, no controls bar), redrawn on
  every JSON change; a trace that doesn't parse shows its problem instead. Smoke check: add a
  channel in the JSON, a lane appears (marks carry `data-mark`).

## Suggested order for the next session

1. Fix 1 (the state machine forgetting keys), with its tests. It is a behaviour bug.
2. Fixes 2, 3 and 4: small, all in gizmos.
3. Item 6 (commit run.sh), then rebuild, smoke test, and release gizmos 0.9.2 the usual way
   (memory: gizmo-repos-release-flow). Bump the instances' version strings, and pin
   dpc-gizmos and gizmo-studio to the pushed gizmos.
4. If there is room: item 5's design written up here first, for agreement before building it.
