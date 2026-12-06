# TinyTop Future Features & Roadmap Ideas

Deferred features explicitly scoped out of current releases so they stay tracked without adding premature complexity.

## Mobile-Responsive Cockpit & Touch UX
- **Target:** Post-`v0.31.0`
- **Summary:** Dedicated mobile-first layout (`<= 760px` viewports and short handheld screens) for monitoring a workstation over LAN or Tailscale from a phone or tablet.
- **Planned Scope:**
  - Graceful vertical scroll unlock on mobile viewports in Cockpit mode (zero horizontal overflow).
  - Mobile-first vertical stack order: 1-column `Status / Be Aware Of` → compact `2×2` KPI tiles → rolling Thermals → History → Top Processes → Filesystems/PSI.
  - Touch-sized `44px` tap targets, compact wrapped HUD bar, and horizontal touch-swipe gestures on the Status and rolling section carousels.
