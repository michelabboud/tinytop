# TinyTop Future Features & Roadmap Ideas

Roadmap items move into the active plan when implementation starts.

## Mobile-Responsive Cockpit & Touch UX
- **Status:** Implemented on the [0.34.0 branch](2026-12-26-034.md). Chromium checks cover 18 viewport and preset combinations. Release verification is pending.
- **Summary:** Dedicated mobile-first layout (`<= 760px` viewports and short handheld screens) for monitoring a workstation over LAN or Tailscale from a phone or tablet.
- **Planned Scope:**
  - Graceful vertical scroll unlock on mobile viewports in Cockpit mode (zero horizontal overflow).
  - Mobile-first vertical stack order: 1-column `Status / Be Aware Of` → compact `2×2` KPI tiles → rolling Thermals → History → Top Processes → Filesystems/PSI.
  - Touch-sized `44px` tap targets, compact wrapped HUD bar, and horizontal touch-swipe gestures on the Status and rolling section carousels.
