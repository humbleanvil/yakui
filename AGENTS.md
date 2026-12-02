# Humble Anvil Studios — Yakui maintenance guidance

This repository is **Humble Anvil's private, independently imported copy of Yakui**. The upstream project is [SecondHalfGames/yakui](https://github.com/SecondHalfGames/yakui). We preserve its Git ancestry and MIT/Apache-2.0 licenses. The initial Eonwright baseline is upstream commit `056de0fdb1cfa350a745698fb22c954e6768af33`.

The `main` branch is the original imported reference; the studio's reviewed integration line is `eonwright`. Keep upstream reference/source history recognizable. Do not automatically sync or mirror-push upstream refs over studio branches.

## Authority and work ownership

- Start from the maintainer-approved Linear task and its current comments. Linear owns delivery scope, authorization, dependencies and status. GitHub owns accepted source and private PR review evidence. Read current Eonwright `AGENTS.md`, the [delivery workflow](https://github.com/humbleanvil/eonwright/blob/main/docs/development/AGENT_WORKFLOW.md#delivery-authority-and-accepted-source), and the accepted evidence and source relevant to the task. This file governs **this private Yakui repository**, not Havenmark gameplay.
- One accountable task owner, one isolated branch/worktree, one focused private PR targeting `eonwright`. Record the source baseline and changed paths. Do not self-approve, merge, dispatch agents or launch hosted CI without maintainer authorization.
- **No upstream contributions or communication** without separate explicit maintainer approval. Do not open upstream issues/PRs, create a public fork, publish internal source or silently change the pinned upstream baseline.
- Private Yakui source changes require explicit maintainer start approval and stay within the approved Linear task scope. New general framework features, platform commitments or UI feature tracks need a distinct approved task.
- Changes to Eonwright's shared `Cargo.lock`, Yakui Git dependency/revision, renderer or Havenmark native UI must have one named integration owner and coordinate with active PRs. Do not edit unmerged H2 or graphics branches.

## Engineering boundaries

- Keep the delta from original Yakui **small, understandable and testable**. Prefer correcting DOM widget reconciliation and state/input lifecycle in their existing owners over a competing UI runtime or a generic app/scene framework.
- Keyed widget IDs are **ephemeral UI state**, never world-object IDs, permissions, server authority or original durable operation identities. Eonwright/Havenmark continue to validate source, version, permission, recipient visibility and operation identity independently.
- Preserve ordinary unkeyed widget behavior; verify nested keyed subtrees, duplicate/removal/reinsertion, focus and pointer/keyboard events, independent UI contexts, and state after reorder. Do not adopt the quadratic UI-02 prototype as production code.
- Preserve license and provenance notices; document the original upstream commit, changed files and narrow source/maintenance strategy. Review upstream changes manually with tests before taking them.

## Validation and safety

- Start from a freshly verified branch and clean worktree. Use a task-isolated `CARGO_TARGET_DIR`, scratch outputs and explicit GUI resource allocation.
- Test affected Yakui crates and their real Eonwright renderer consumers; include failed input/lifecycle sequences, node/cost measurements and relevant Rust format/Clippy/test checks. Distinguish source-reviewed from author-executed validation and mark unrun checks **NOT RUN**.
- Do not run destructive dependency-cache cleanup, unreviewed setup scripts, force-push/mirror-push into the maintained branch, or other commands unrelated to the approved work. Avoid changing user-global Cargo or Git configuration.
- If an important invariant, licensing obligation, cross-repository ownership or resource allocation cannot be resolved within this scope, stop and report the smallest specific blocker.

The imported upstream `AGENTS.md` was replaced here because its contents were not suitable as studio development guidance. Preserve that historical source in the original upstream Git commit rather than copying it into active agent instructions.
