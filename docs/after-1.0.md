# After 1.0: the big overhauls

Four pieces of Studio are good enough for 1.0 but are each due a redesign once 1.0 is out. Each
one is bigger than a fix: it changes how a block is edited or what a package declares. They are
listed here so that nothing done before 1.0 works against them. The smaller items are in
[packages.md](packages.md), under "Later".

## 1. The trace editor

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

## 2. The network editor, split into two generators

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

## 3. A gizmo with several views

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

## 4. The keyframe editor

**Now:** the Drawing tab lists keys, each with stops; a stop is a table of element-attribute
values typed in by hand (`#seg-a-body fill [0.83, …]`).

**Wanted** (packages.md "Later", item 24):

- each key a slider with stops, edited the way gradients are edited in Inkscape;
- click an element in the drawing to pick which of its properties a stop sets, then set the
  value with a colour picker, a number or a drag;
- see the drawing change while dragging a key's slider;
- copy a stop from one key to another.
