# Changelog

## 1.0.0 (2026-12-11)

- Studio loads a package's editors only from its own origin, or from an origin you allowed once
  (asked in a dialog, remembered in the browser).
- gizmo-package lists the core types (`CORE_TYPES`, `is_core_type`).
- Studio: the memory panel shows each drawing key's start value (its base) instead of “base”.
- **Studio: the Trace tab shows the trace** as lanes (read-only) above its JSON, following every
  edit: samples as a line, events as ticks, intervals as bars.
- **Studio: pointing at a view in the preview lights up the tab that edits it** (the drawing,
  a timeline's trace); the controls bar lights the sidebar's Controls box.

## 0.10.0 (2026-12-11)

- **State machine: conditions and captions read picture keys.** A transition's `if` and a
  caption's `{name}` see the picture keys the states set (where the picture is heading) as well
  as memories; a memory wins over a key of the same name. Right-hand sides of memory changes
  read them too. Live bindings (`key = memory`) still read memories only.
- **Keys are predefined memories.** The engine learns the drawing's keys (start: 0 within the
  key's range), so a condition may read a key no state sets. Studio's memory panel lists the
  drawing's keys first (marked as from the drawing; not renamed or removed), and a memory may not
  take a key's name. A state's panel has one **Sets** table for keys and memories (grouped in its
  drop-down) instead of “Sets in the picture” plus “Changes memory”. Condition drop-downs list
  keys after memories. A key set to a memory says “follows memory” in Sets.
- Timeline marks carry `data-mark` (their id), `data-kind` and `data-draggable`, so tests can
  find and drag them.

## 0.9.2 (2026-12-11)

- **State machine: keys keep their values.** Entering a state applies its keys on top of the
  picture so far; a key the state does not set keeps its value instead of falling back to the
  drawing's base (like memory). Start and Reset show the base plus the initial state. The step
  slider shows the base plus every step's keys up to the chosen one; jumping to a state keeps
  the current picture and applies that state's keys. This changes how existing machines look.
- Gallery: `cmos-trace` no longer lists `time_readout`, which no control provides.
- **A new trace player previews straight away**: `/trace` starts as an empty trace (0 to 1 s,
  no channels), so the preview shows an empty timeline instead of problems.
- **No accidental text selection while dragging** views, sliders, tabs, instance chips or
  handles (`<body>` carries `gizmo-dragging` during a drag).
- Studio: below 900 px the sidebar sits under the pane instead of squeezing it.
- Studio: several "Edit the … by hand" buttons in an editor's header are separated by " · ".

## 0.9.1 (2026-12-11)

- **Traces: events, intervals, and how they look.** A channel is a signal (analog, digital) or
  holds times: events, or on/off intervals (`kind: "intervals"`, `spans`). Each such channel
  can show bars, arrows (up at an event or where an interval starts, down where it ends) and a
  line at 0 between them. The player's Playback › Channels sets this per channel, together
  with what readers may drag: one edge, one pulse, or the whole channel. It replaces `drag`.
  The timeline draws arrows (a new `arrow` mark). DPC plateaus are filled bars again.
- **State machine: states change memory where you see them.** The state's sidebar panel has
  “Changes memory (on entering it)”, with one line per memory. The floating memory panel has
  column headings (name, start, entering <state>).
- **Two views of one thing, said in words:** a source's tab says what it makes (“Makes the
  Trace: it follows every change here. Edit the Trace by hand”). A copy says it no longer follows
  its source, and offers to make it from that source again.
- **Adaptor settings appear only when they apply:** a block can be the settings of an adaptor
  (`Block::settings_of`, manifest `settings_of`). Studio shows it only while that adaptor makes
  a block. So the trace player's “Reading simulator output” (formerly “Import”) shows only for
  a trace read from a simulator's file.
- **A block held as JSON fills its tab** (a trace held by hand).
- **Docs:** [docs/backlog.md (After 1.0)](docs/backlog.md) plans the four redesigns after 1.0: the
  trace editor, the network editor split into two generators, gizmos with several views, and
  the keyframe editor.

## 0.9.0 (2026-12-10)

- **State-machine editor, roomier:** the graph fills the editor and pans (drag the background,
  the wheel) and zooms (⌘/Ctrl + wheel, the zoom buttons; the percentage fits it again), as
  schem's editor does. The memory table is a compact panel floating over it (name and start;
  what the selected state does; label, unit and readout behind ⋯; it folds away). A new machine
  has no states: + State adds the first, where it starts.
- **New instance from a generator:** “Start from” also offers the sources a gizmo's blocks can
  be generated from (“A Network (makes the Drawing)”, “A Schematic …”): the source at its start
  value, every block it makes made from it. A source starts from a working example: a network
  as the sequence A → B (before, an empty one, which failed: “Not a network”), a schematic as
  the inverter.
- **A generated block belongs to its source:** kept as a plain copy (“keep as plain SVG”), it
  still belongs to the source that made it, which stays, so the source's menu and the block's
  make it from there again. Making it from another source is “Switch to …”, which asks first and
  removes the old source unless it still makes another block (Hold the earlier one again brings
  it back).
- **Direct input's example is the robot arm** (arm2d's drawing, with sliders for its joints,
  the target pose and the links' effort), instead of the lamp.
- **Studio: one list of instances.** The top bar lists every instance of the project, each
  with its gizmo; the gizmo switcher goes. “+ New instance” asks for the gizmo. An instance's
  gizmo (on its chip) opens “Change the gizmo”: blocks both gizmos have stay, the dialog says
  what is dropped. A browser session's instances, kept per gizmo before, are read into one list.
- **Studio on a folder removes instances:** × moves the instance's folder to the system Trash
  (`DELETE /api/workspace/instance`; `$GIZMO_TRASH` puts it elsewhere).
- **Studio: a generated block has no tab.** While the drawing is generated (from a schematic, a
  network), its Drawing tab is hidden; the source's menu keeps it as plain SVG again (its tab
  comes back) or holds the earlier one.
- **State-machine editor:** clicking a state selects it (the pointer capture sent the click to
  the graph's box, which cleared the selection); the graph fills the editor and fits the
  drawing to it; one memory table (label, unit and readout are its columns; the sidebar's
  Memory panel goes); picture keys in drop-downs are plain text (`V_in · v(in) (V)`, not raw
  TeX); a new transition is labelled by its event's label.
- **The traffic light counts crossings:** the state-machine example has a memory (shown in the
  bar and a caption), a state that adds to it, and conditions on it (a long green after every
  third crossing).
- **Traces have event channels** (`kind: "events"`, `events: [t…]`; spikes, requests), drawn as
  ticks. The trace player lets readers drag them (`drag`: the channels; a whole channel or one
  event) and reverse their order (`reverse`: a button), and Reset brings the trace back.
- **Live adaptors:** an adaptor can take a reader's edit of its output back into its source
  (`Adaptor::live`, `feedback`; `live_adaptor`), with knobs: sliders it offers readers
  (`Adaptor::knobs`, a simulation's parameters). The generated instance names such blocks
  (`"live"`), and the engine gets a way to make them again (`Gizmo::set_regenerate`): the trace
  player re-makes a generated trace after each drag, and shows the knobs in its bar.
- **Named examples:** a package offers any number of examples (`Package::with_example(id,
  label, doc)`, replacing `with_demo`; a component brings its own, `Component::examples`). The
  manifest lists them (`examples`, replacing `demo`); `GizmoPackage::example(id)`, the export's
  `package_example(id, example)`; `gizmo new --example[=<id>]`, `new_instance`'s `example` (an
  id); Studio's New instance dialog has “Start from”.
- **DPC figures are trace players:** `dpc-svg` is gone. dpc-gizmos' network
  (`gizmo_dpc::package::DpcNetwork`) makes a gizmo's drawing and a trace player's trace (its
  simulation, simulated again in the page after a drag, Reverse or a slider: Plateau, PSP); the
  blog's four figures are trace-player instances and the trace player's examples in Studio.
  Their Time warp slider is gone (drag a channel instead).
- **`gizmo mcp`: `add_file`** copies a file from this computer into an instance's `assets/` and
  points a file block at it, so an agent can attach a recording.
- **Studio on a folder and `gizmo mcp` read changes made on disk:** an edited instance folder is
  reloaded (one undo step), new folders appear and removed ones go, also while the page waits;
  before, the folders were read once and the next save overwrote what changed.
- **Inspector sliders step onto round values:** the step is a power of ten (0.01 for −0.25…1.25,
  so 0 is a step), and small ranges (a current in amperes) get fine steps.
- **Imported traces keep the simulator's names:** a channel's id is its name in the file
  (`v(in)`, not `v_in`), so it matches the drawing's keys without a rename; a renamed channel is
  labelled by its new name.

## 0.7.0 (2026-12-10)

Cuts before version 1: one way to do each thing.

- **Gallery:** figure 1 is a new inverter, made from a schematic with `gizmo mcp`: V_in drives
  the gates directly (no `x` port), readouts for V_in and V_out, sliders with names.
- **Smaller exports:** a page runs `generated/instance.json` (adapted blocks filled in, written by
  `generate`), so its module needs no adaptor; `export!(packages, runtime)` exports only what a
  page runs; Studio exports each gizmo with its own module (0.4–0.6 MB instead of 1.3 MB).
  `package_views(id)` gives a package's views; the page runtime uses it instead of the manifests.
- **One keyframe evaluator:** gizmo-keyframes also formats values (patches and `frame_at` carry
  attribute text; `gizmo-host.js` and the keyed-SVG editor only set it), has text values and
  floating keys (`NaN`, a `floating` table in the keyframes); `render_frame` and schem's
  `render_schematic` use it, and schem's editor in Studio gets its frames from the package.
- **State-machine editor, redesigned:** drag states, draw transitions from a state's handle,
  select a state or a transition for its panel; conditions built from drop-downs (nesting); the
  memory table beside the graph, with faint lines to what the selection sets or reads.
- **Motion belongs to the drawing:** engines no longer integrate `<key>:phase` keys over time
  (`advance_phase_keys` and the players' `phase_speed` setting are gone). A schematic's current
  flow is an SVG `<animate>` on the dashes; the current sets its speed and direction
  (`probe-…-flow-run.to`), so frames are only computed when a value changes.
- **Studio on a folder, and agents:** `gizmo studio <project>` works on a project's instance
  folders (saved on every edit, changes from elsewhere shown live); `gizmo mcp <project>` is an
  MCP server on them (instances, blocks, validate, render, undo, `open_studio`) with every
  package's tools (`Component::tools`, `gizmo_package::Tool`); gizmo-components `render_frame`
  draws a frame without a page. schem-cli's editor server, standalone editor page and MCP server
  are gone (`gizmo mcp` with schem-gizmo's tools replaces them); notes in schem's editor are
  edits of the schematic, which an agent reads with `get_notes`.
- **Circuits in volts:** a drawing from a schematic keys its probes in volts and amperes, with a
  `quantities` table (unit, range, label) in its keyframes; the state machine's Set rows name
  them with their unit and range.
- **Drawings by the package:** `Package::drawing(name, f)`, `Component::drawings()` and
  `package_draw(id, name, value)`; Studio gives editors `draw(name, value)`. The state graph is
  drawn by gizmo-player (`fsm_graph`), no longer by the editor's `fsm-graph.js`; the keyed-SVG
  editor evaluates keyframes through `SvgView`'s drawing `frame` (gizmo-components `frame_at`,
  gizmo-keyframes), no longer its own `keyAt`.

### Breaking

- **State machines change things only through a state's `set`.** Gone: state `values`,
  `on_enter` / `on_exit`, transition effects (`do` / `effects`), the linear `steps` shorthand,
  string forms of `set` (`"n + 1"`, `"+= 1"`, bare numbers: write `{ "op", "value" }`), and guards'
  `var2` (use `value` with a variable name). Configs with any of them are refused. A transition
  without `to` enters its state again, so its `set` runs again. `KeyframeStepperGizmo` is gone.
- **State machines:** transitions are one list, `transitions: [{ from, to, on | after |
  always, if, label }]` (no per-state `transitions` / `after` / `always`, no transition without
  `to`); conditions are `if: { op, a, b }` trees (`>= > <= < == != and or not`; a side is a
  number, a memory's name or a condition), replacing `guard` (`var`/`value`, `all`/`any`/`not`).
  States may have `pos`.
- **No `:phase` keys:** drawings with a `<key>:phase` key (dash offset integrated by the engine)
  need an `<animate>` instead, steered by the key itself. The players' `phase_speed` setting is gone.
- **`circuit-fsm` is gone** (cmos-gizmos): any gizmo in gizmo-studio can take its drawing from a
  schematic, which is the same thing. schem-gizmo's feature `packages` went with it.
- **CLI:** `init` (and the `examples` feature), `inspect`, `eval`, `render-svg` and
  `convert-trace` are gone (Studio converts traces when they are added). gizmo-author keeps only
  `svg_xml::collect_svg_ids` (with its parser) and `trace_convert`.
- **New instances start empty**, in Studio and with `gizmo new` (`--example` for the package's
  example); Studio no longer adds a demo instance to a gizmo without instances.
  `GizmoPackage::blank()` makes the empty instance; `demo()` is only the example (no longer
  falls back to the blocks' defaults). fsm's default machine is one state.
- **Links** point at leugering.science (Studio, gallery).
- **gizmo-core:** views in capabilities are objects (`{ "id": … }`); bare strings are refused.


Studio is laid out by its packages: every editor runs in Studio's page, its views are panels
(tabs and sidebar boxes), and the sidebar shows what the open tab needs. Package contract **2**.

### For package authors (breaking)

- **Package contract 2.** The manifest gained `panels`, block `place` and `default`, and
  `description`; `suggested_editors` is gone; `package_editors()` lists `{ id, label, types,
  module }`. Studio refuses modules built against contract 1: rebuild them with this gizmos.
- **Editors are JS modules only.** The frame protocol (`frames.js`, `editors/protocol.js`,
  message protocol v1) and editors by URL are gone. An editor exports `types`, `views` and
  `open({ value, onChange, wasm, context, show })`; its session has `mount`, `update` and
  optionally `issues`, `tools`, `sources` (ways to fill the block, offered in Studio's block menu)
  and `close` (docs/packages.md, "Editors").
- **`gizmo_package::Editor`** has no `entry` and no `files`; `module` is required.
- **Editor files are a folder the crate declares** in its Cargo.toml instead of bytes embedded in
  it:

  ```toml
  [package.metadata.gizmo.editors.<id>]
  path = "../../editors/network"   # relative to the Cargo.toml
  exclude = ["pkg"]                # optional
  ```

  A Studio's build copies the folders next to its module. `gizmo editors` is gone. A crate offers its
  editor through `editors()` when its `editor` feature is on.
- **Studio moved out of gizmos.** gizmos keeps Studio's page (`web/studio.html`, `web/studio/`,
  declared in gizmo-package's Cargo.toml as `[package.metadata.gizmo.studio]`); the hosted Studio
  is assembled and deployed by its own repository,
  [gizmo-studio](https://github.com/jleugeri/gizmo-studio) (the former `studio/` crate and
  `scripts/build-studio.sh`), at a new address: jleugeri.github.io/gizmo-studio. Its `Cargo.lock`
  pins gizmos and the package repositories, so pushing them no longer breaks a deploy. gizmos'
  Pages is the gallery alone, built from gizmos alone.
- `gizmo_cli::run_studio(packages, web)`: a Studio's `gizmo`, whose `gizmo studio` serves the
  Studio's built site. `gizmo studio --web` no longer defaults to gizmos' `web/` for a Studio.
- `gizmo-site` (crate `site-wasm`): `gizmo` with the player packages, for the gallery.
- **Packages place panels and blocks**: `.panel(Panel::new(editor, view, block).main())`,
  `Panel::studio("preview").hidden()`, block places `main`, `sidebar`, `hidden`, and ranks.
- **New**: `Package::description(text)` (shown in the gizmo menu), `Block::default_value(v)` (a
  block's first value in Studio), `#[schemars(title = "…")]` on fields gives forms their labels.
- gizmo-package turns on schemars' `preserve_order`, so serde_json keeps keys in insertion order
  wherever it is built with gizmo-package (forms show fields in declaration order).

### Studio

- Editors' views are panels; an editor shows or hides its sidebar panels (`show`) and adds
  controls to its tab's header (`tools`). The sidebar follows the open tab and disappears when
  empty.
- New editors: the SVG keyframe editor (drawing, selected element, keys, JSON), the state-machine
  editor (graph, machine, selected state, variables) and the controls editor (the figure's actual
  controls with the Preview tab: show, hide, rename, reorder). dpc's network editor is a module.
- The gizmo menu shows every gizmo with its description and instance count, with Open and
  New instance….
- The instance chip renames (double-click) and removes (×); the caption is edited under the
  preview; files are added, and deleted, in the fields that use them; unused files are warnings
  with Delete; problems are listed from the status line.
- Preview is shown as a page shows it, fitted to the view ("Fit to view") or at full width.
- "Generate from…" can be undone ("Hold the earlier one again"); a source block only feeding
  adaptors stays out of the way until something is generated from it; optional blocks can be
  unset again.
- One menu per block, labelled with where the block stands ("Held here", "Generated from
  Schematic"): "Edit with" (the editors, when there is a choice) and "Get it from" (Load SVG…,
  Load keyframes…, Generate from …, Edit a copy, Hold the earlier one again). Type names such as
  `gizmo/keyed-svg@1` are gone from the UI; a block's ⓘ shows them, with its place, editor and
  adaptors.
- Keyframe editor: each key has a slider over its stops (stops as ticks under it, interpolated as
  the engine does) and one 👁 that shows it on the drawing; stops lost theirs. A stop's values are
  rows of element, attribute and value instead of JSON.
- State-machine editor: "+ Row" in a state's Set adds the first key or variable it does not set
  yet (it used to reset an existing row's value), and a key another row sets cannot be picked
  twice.
- Form fields are labelled in words and come in the order they are declared.
- `studio.html?store=<name>` keeps a separate session. gizmo-studio has a smoke test of Studio
  without dependencies, export included, which its CI runs in headless Chrome before deploying.

### Packages and the page runtime

- The state-machine demo is a traffic light with a button to cross.
- A label an instance gives a control stays (the engine's no longer replaces it).
- schem's editor (cmos-gizmos): an unset schematic opens blank; its animation loop runs only while
  the canvas is shown.

### Known gaps

- schem's editor runs one session per page (a package with two schematic blocks would share it).
- Uploaded packages bring no editors; a package loaded by URL needs its editors published in
  `editors/<id>/` next to its module.
- Every exported figure ships one runtime module with all of Studio's gizmos (about 2 MB).
- Existing instances keep their documents: only new state-machine instances get the traffic light.
