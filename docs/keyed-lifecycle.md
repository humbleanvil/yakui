# Studio keyed-widget lifecycle (UI-04)

Candidate for [Eonwright #86](https://github.com/humbleanvil/eonwright/issues/86).
This is the private Yakui source cut, **not accepted Eonwright integration**.
The separate private-source review/authorized merge must precede Eonwright's
production dependency/lock/native UI change. No upstream contribution or hosted
CI is part of this work.

## Cause and design checkpoint

Original source: `SecondHalfGames/yakui@056de0fdb1cfa350a745698fb22c954e6768af33`.
Studio baseline: `humbleanvil/yakui:eonwright@d5d42de4c3427516b0483bd99edf4b958ae0430f`.
MIT and Apache-2.0 licenses and original history remain intact. This branch
keeps all Yakui crates in this one workspace/source. Its SE-424 maintenance
patch replaces `anymap` with per-DOM standard-library typed storage and replaces
the unmaintained `paste` macro dependency with pinned `pastey`; it preserves
the existing widget macro re-export path and does not change font/text shaping.

Positional sibling matching transfers button presses, editor focus/cursors and
scroll offsets to a different semantic row after reorder. UI-03 cancellation
cannot reconstruct stock private editor/scroll state. Mutating public child
vectors externally would take responsibility for private allocation, retirement,
layout, focus and build traversal. The existing DOM owns that work here.

Each active parent's build indexes its old keyed children once and appends
matched/new handles in requested order. One temporary map holds either an old
candidate or an already-claimed key; it also rejects duplicates. Unkeyed children
use an independent ordered queue. Missing candidates retire recursively through
the existing arena/removal/layout path. There are no repeated sibling scans or
vector insertions. Matching/removal is expected O(n), temporary indexing O(n),
and the build stack follows nesting depth. Key maps exist only for actual keyed
parents and are dropped at the end of their build. Child vectors retain reusable
capacity; node arenas/removal buffers can retain their workload high-water
capacity, rather than historical key tombstones.

The intended enduring contract is ephemeral subtree identity and explicit input
ownership, independent of games. The Yakui implementation and API spelling stay
replaceable. This is not a world identity, authorization, inventory or operation
system. Eonwright/Havenmark must retain current target/source/permission/recipient
and original-operation checks, including uncertain outcomes.

## Identity and lifecycle

- `Dom::begin_widget_keyed` and `do_widget_keyed` accept a parent-local `u64`.
  A surviving key, type and callsite retain the widget and its nested state.
- Duplicate keys under one parent panic before updating/aliasing the duplicate.
  Equal keys under different parents/contexts are independent.
- Keyed type/callsite change replaces the entire subtree and its handles.
  Removing a key for a build retires it; reinsertion/reparenting starts fresh.
- Mixed unkeyed siblings match by ordinal among **unkeyed** siblings. Ordinary
  all-unkeyed widgets retain positional matching and existing type/callsite
  recreation. Converting a widget between keyed and unkeyed starts fresh.
- `WidgetId` includes a checked process-local DOM owner plus arena generation.
  DOM/layout lookup rejects foreign handles, including retired contexts. Handles
  are not persistent IDs and may not be serialized or shared across processes.
- A held pointer press follows its surviving widget. Releasing over another row
  cancels it; following the original row and releasing over it may activate it.
  Layout completion refreshes pointer intersections even without CursorMoved.
  A response queued before reorder stays with its original surviving key; remove
  or explicit cancellation discards it. This policy does not validate game data.

Example: key the stock container, not just the label/button inside it:

```rust,ignore
let dom = yakui::context::dom();
let row = dom.begin_widget_keyed::<yakui::widgets::ListWidget>(
    local_key, yakui::widgets::List::column(),
);
// Arbitrary stock descendants keep their own local state while this row lives.
yakui::widgets::TextBox::new().show(draft);
dom.end_widget::<yakui::widgets::ListWidget>(row.id);
```

## Input ownership

Send `Event::CancelInput` when OS focus, modal/camera input ownership or source
context is invalidated. It clears focus, physical held-state bookkeeping,
pending navigation and queued stock actions, and sends `WidgetEvent::InputCancelled`
once to every live widget. Stock buttons/checkboxes clear presses/actions;
textboxes and draggables clear drags; sliders clear pending confirmation. Custom
widgets that queue actions or drag state must handle the same event. Editor
contents and scroll offsets survive; clearing focus clears editor selection.
Cancellation is an exceptional O(live nodes) traversal, not a per-frame fence.

A missing release does not block the first fresh press. Hosts must distinguish
OS autorepeat (`Event::KeyRepeated`) from fresh physical down. Repeats are bound
to the focus that received the original press; they cannot arm another widget.
Editor/navigation repeats remain deliverable while that ownership is valid;
button/checkbox Enter activation occurs once per physical down. `key_held` lets
the platform bridge discard stale repeat text as well as the key. `yakui-winit`
routes Focused(false), OS repeat metadata and associated text through this policy.
Event enums are additive; exhaustive adapters need to handle the new variants.
Custom `WidgetEvent::KeyChanged` destructuring must account for `repeat`.

A visual Layer/Opaque alone still does **not** establish modal input ownership or
a keyboard focus trap. An exploratory overlap cut confirmed the existing
release-bubbling behavior can reach a still-mounted underlying button without
cancellation. The maintained overlay regression explicitly cancels on ownership
change. General modal routing is outside UI-04; consumers must send cancellation
before transferring input ownership. Raw mutable DOM access can also bypass the
supported lifecycle and is not a reconciliation API.

## Validation and delivery

`yakui-core/src/dom/tests.rs` tests real DOM matching, mixed/unkeyed children,
duplicates, nested parent scopes, complete type/callsite retirement, removals
without accumulated history and foreign handles. `yakui-widgets/tests/keyed_lifecycle.rs`
uses stock nested TextBox/Scrollable/Button trees and actual input/layout. It
checks selection replacement, focus, cursor, scroll, stationary/moving targets,
queued responses, removal/reinsertion, Tab/Enter, cancelled/lost-release/repeat
input, independent/remounted contexts, other stock controls and churn/retirement.
The existing layout/input regressions and visual-layout snapshots remain intact.

`cargo run --release -p yakui-widgets --example keyed_cost` measures actual widget
build, finish/layout and CPU paint separately, at 64/256/1,024/4,096 rows. It reports
p50/p95/max, samples, live/retired nodes, CPU texture payload and record/ID sizes;
`--unkeyed` is the same-source positional control. Reverse/remove/insert churn
occurs every third frame. Use **separate Cargo target directories for each source
variant** and inspect the compiled manifest path printed on stderr. A preliminary
shared-target run reused the wrong executable and is excluded from evidence.

Performance results, exact tested source/environment/lock, raw logs and commands
are attached to the private PR. These CPU tests do not establish native/GPU cost,
allocator totals or OS focus/IME behavior. Independent source review/execution,
private-source acceptance, actual Eonwright renderer/H2 integration and its
native/headless/SQL/Quinn/full local gates remain pending. Linux/Windows, OS IME,
accessibility, device loss and physical GPU resource retirement are NOT RUN.

The UI-04 integration owner maintains this patch and chooses any upstream update
manually: compare against the original pin, inspect DOM/input/widget changes,
rerun the regressions/cost probe, and review renderer/native consumers before
changing the immutable shared source revision. Never auto-sync upstream. If
these semantics require maintaining a broad editor/layout fork, stop for the
maintainer's toolkit decision. Integration must pin yakui/yakui-wgpu/yakui-winit
(and their shared core/widgets) to one reviewed immutable studio revision.

## Private source-review correction

The independent review of `f038decb0c087fe42e11edfe8522ce71750f3f71`
found that `LayoutDom::set_pos` still indexed its arena directly and bypassed
owner-qualified lookup. It now uses `get_mut`, making a stale/foreign handle
inert while preserving same-context positioning. The layout-surface audit also
found that `calculate`, `enable_clipping` and `new_layer` accept a DOM reference:
they now enforce the current layout-pass owner before touching traversal,
clipping, layers or node storage. A foreign widget is checked before traversal
entry. Incorrect layout-pass calls are programmer errors and panic before any
mutation; `calculate_all` remains the explicit operation that can replace the
layout's owning DOM. Private removal/position resolution consume only that
owner's internal traversal. Raw mutable node records remain an escape hatch,
not a supported cross-context API.

Two real-DOM regressions reproduce the former bypasses and check both foreign
rejection and valid same-context positioning, including identical arena slots.
Independent re-review/acceptance and Eonwright integration are still pending;
the historical CPU evidence remains qualified at its original `f038decb` source.
