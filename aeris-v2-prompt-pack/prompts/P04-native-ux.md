# Native UX and desktop polish

Read `plan.md` and repository AGENTS.md first. Work in the existing Aeris checkout and preserve user changes. Inspect actual files, branch, current status and evidence. Implement and test the scoped requirements; skip only proven behavior. Do not invent paths or results. Use the existing architecture, no full-engine substitution, no security bypass, no destructive git operations or publication. Report changed files, commands, PASS/FAIL/BLOCKED IDs, artifacts and exact next steps. If a dependency is missing, record it and implement the safe reachable slice.

## Scope

UI-01–14, §4

## Execute

Exercise every menu, setting, shortcut and visible control on real app. Fix broken behavior before styling. Refine native window, tab strip, omnibox, context menus, focus, downloads/history/bookmarks/settings, error pages, permission prompts, first-run and profile/session recovery. Respect light/dark/system, accessibility, DPI, keyboard, IME and reduced motion. Preserve trusted origin UI boundary. Capture actual native screenshots, test Linux Wayland/X11 and Windows where available.

## Exit gate

Interaction registry, real screenshots, accessibility/manual and automated evidence, no inert controls.
