# Context-local exclusive input (UI-05 private source cut)

This is the separately reviewed private-source prerequisite for
[Eonwright UI-05 #93](https://github.com/humbleanvil/eonwright/issues/93).
The maintainer directly approved this narrow amendment on 31 October 2026 after
[the corrected checkpoint review](https://github.com/humbleanvil/eonwright/issues/93#issuecomment-6548776459).
It does not implement the Eonwright multi-surface host or authorize its merge.

Baseline: maintained private `eonwright@5f0b8df3f96014c64ca9f70fea9219f4c40ed6d3`.
Original upstream ancestry remains `056de0fdb1cfa350a745698fb22c954e6768af33`, with
MIT/Apache-2.0 notices preserved. No dependency, renderer/painter or game-authority
change. Target the private `eonwright` branch; no upstream contact or hosted CI.

## Cause and ownership

Layer orders drawing/hits, Opaque sinks some hits, and Trap confines navigation
already inside it. None forms an exclusive dispatch domain. Tab from no focus
starts at the global root; pointer outside/move callbacks bypass hit priority.
The correction belongs in the existing input dispatcher and navigation walk.
There is no host-side event router, copied editor or widget decorator framework.

`Yakui::set_input_scope(Some(root))` admits a live, same-DOM subtree.
`input_scope()` and `focused_widget()` return local diagnostic handles. Invalid
roots return `InvalidInputScope` without changing the installed scope or input.
Changing a scope cancels all original presses/repeats, pending navigation and
queued activations, clears focus, and retains a known pointer position for a
fresh stationary press. Reapplying the same live root is inert.

The dispatcher filters ordinary callbacks, including outside/move/hover/wheel,
keyboard/text/preedit and focus entry. Navigation starts at the scope from None
and stops climbing at its root. Custom navigation results and reentrant widget
focus requests also pass admission. Cancellation callbacks cannot restore focus
or queue navigation. Key releases, like repeats, require the original key owner.

When a root retires, its owner-qualified handle stays installed with an empty
admission set: input remains consumed, including outside clicks, until explicitly
cleared or replaced. Empty scopes do not expose background controls. Clearing
never automatically restores focus or replays input; a host may explicitly
request a still-live safe focus. Focus-loss cancellation preserves the scope.
Viewport/resize and explicit control events remain lifecycle operations.

The admission set is a derived index refreshed after each DOM build, before
layout/event hooks can request focus. This avoids borrowing DOM nodes from inside
an already-borrowed widget event. It traverses only the scoped subtree, reuses
HashSet capacity up to that scope's high-water count and drops the index on clear.
Unscoped builds do not construct an index. Raw mutation of DOM topology or direct
calls into erased widgets remain existing escape hatches, outside this contract.

Hosts must cancel input **before** building a newly opened surface and consuming
widget responses, then install its completed root before routing more input.
The toolkit cannot revoke an action already returned to application code.
`InputCancelled` and focus-loss notifications intentionally reach the old owner
for teardown; covered widgets receive no ordinary input callbacks.

## IME and editor limits

`Event::TextCommit` keeps an IME commit distinct from ordinary `TextInput`.
The winit bridge now uses it. Preedit belongs to its original focused widget;
cancellation/focus transfer removes uncommitted preedit and rejects its late
terminal commit. A new nonempty preedit starts a new composition. Empty preedit
clears the display without discarding the commit's original owner. A normal
commit replaces preedit once, even without a redundant empty-preedit event.

Only preedit cleanup is added to stock TextBox cancellation. Contents/cursor/
scroll behavior is retained; **selection-on-blur is unchanged**, with a regression.
Key-up fencing and cancellation of preedit on ordinary focus transfer also apply
unscoped; these deliberate ownership corrections do not change normal matched
key presses, direct text or stock layout/reconciliation.

OS events carry no composition transaction ID. After cancelling a composition,
the next terminal commit is conservatively discarded unless a new nonempty
preedit has established a new owner. Fresh physical key/pointer presses and
ordinary text are not suppressed. Producers must use `TextCommit` for IME commits
and `KeyRepeated` for OS autorepeat. Other bridges, including SDL, are not
qualified here; the SDL producer still translates commits to ordinary text.
This is ordered typed-event evidence, not physical OS IME certification.

## Author evidence and limits

Runtime source: `030353b850691643dc0a08d7fe266f57edfbbd4d`.
Author macOS/aarch64, Rust 1.99.1. The new real-widget suite has 13 scenarios:
empty/removed scopes, Tab/Shift-Tab/arrows/Enter, stale releases/repeats/queued
clicks, missing old release and fresh stationary press, reentrant focus and
navigation, pointer inside/outside/move/hover/wheel, text/IME, two contexts,
repeated retirement/remount, stock cursor/scroll and CPU paint after DPI/resize.
Existing keyed/unkeyed lifecycle and layout tests remain part of the gate.

Disabling the central dispatch guard makes the covered-callback test fail;
restoring it passes. A separate temporary Cargo consumer uses the actual
Eonwright `render::ui::Context` at accepted engine main `010604b1` (UI-05 branch
`bd58d3d0`) with an immutable local-Git patch to this source. Its scoped Tab,
removed child, text/commit, retired root and independent unscoped Context pass.
Eonwright's production manifest/lock and accepted Yakui pin remain unchanged.
The first consumer attempt using nested path patches failed workspace discovery;
the immutable Git-source consumer is the exercised path.

The existing release `keyed_cost` consumer adds `--scoped` to index the entire
DOM as a deliberately broad input root. Six alternating runs (three each mode)
cover 64/256/1,024/4,096 real button rows, idle and reverse/remove/insert churn.
Each row below is the median of three run p95 finish/layout samples, microseconds;
the finish phase includes scope-index refresh. Full build/layout/CPU-paint
p50/p95/max and DOM/texture observations are in raw evidence.

| Rows | Idle unscoped / scoped | Churn unscoped / scoped |
| --- | --- | --- |
| 64 | 7 / 11 | 17 / 22 |
| 256 | 32 / 62 | 46 / 61 |
| 1,024 | 144 / 198 | 208 / 236 |
| 4,096 | 716 / 829 | 1,329 / 1,264 |

All 48 configurations retire to eight DOM/layout nodes (peak 20,488), then clear
the scope index. This is shared-host CPU timing, not a calibrated budget, GPU
measurement or speedup claim; differences in build/paint timings include noise.
No total allocator/HashSet-capacity or GPU heap accounting is claimed.

Native window/Metal presentation, physical IME/autorepeat, SDL/Vulkan/platform
bridges, Linux/Windows, camera/egui arbitration, painter retirement, complete
1/4/16-surface host and PG/Quinn/full Eonwright gate: **NOT RUN** in this source
cut. The Eonwright host and production pin update await a separately reviewed
private-source merge. Author results do not constitute independent review.
