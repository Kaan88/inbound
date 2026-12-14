# Inbound desktop on markdown-shared-rs

| | Plan | Mockup | Estimated Windows effort |
|---|---|---|---:|
| A | [Use the existing toolkit](plan-a.md) | [Open Plan A](mockup-plan-a.html) | 20–30 person-weeks |
| B | [Extend the toolkit](plan-b.md) | [Open Plan B](mockup-plan-b.html) | 28–42 person-weeks |

The mockups open offline. Use the screen picker above the window to visit all views and dialog states, and switch between light and dark there. The controls use fixture data. The picker is part of the review page. Plan A uses the toolkit's solid palette and one-window layout. Plan B shows the proposed transfer visuals and secondary windows in the same design language.

Browser verification covered navigation to all 179 Plan A and 180 Plan B scenes, package disclosure, both themes, and selected wide and narrow layouts. The plans estimate Windows work. Native rendering, IPC behavior and assistive technology are spike and release checks.

Start with the feasibility phase of A. Choose B for the replacement frontend if the spike meets the Windows accessibility, responsiveness and lifecycle gates. Keep WinUI available during implementation and rollout. See [shared IPC, platform integration and acceptance](shared-implementation.md), including source revisions and evidence limits.
