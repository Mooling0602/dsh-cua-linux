# Desktop support roadmap

English · [简体中文](roadmap.zh.md)

This is a design record, not a list of supported desktops. See the [provider reference](../src/cua-linux/README.md) for available operations and the [test guide](../tests/fixtures/README.md) for evidence. Record new decisions here with their status, version and rejected alternatives.

## Open work

1. **Discovery and launch.** Build an installation-first catalog that can distinguish same-name apps and multiple installations even when discovery is incomplete. Define how to authorize additional instances, single-instance forwarding and launchers that hand work to another process group. A pre-existing window is not evidence of a new launch.
2. **Workspaces and outputs.** Keep execution environment, workspace and monitor independent. Leave `onCurrentSpace` as `null` when unknown; do not infer it from `isOnScreen`. Treat workspace switching and restoration as separate capabilities. Define how delivered screenshot pixels map across output changes, rotation, fractional scales and hotplug before extending monitor selection in the Host API.
3. **Desktop input.** Evaluate [RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) and [ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) within one authorized session. Check device types, EIS or D-Bus Notify support and mapping to the selected stream. Optional stream position and size are compositor coordinates, not necessarily pixels. InputCapture receives events; it is not local injection. Study user-activity pauses and stop controls separately from target verification.

## Why strict visual control needs desktop support

The goal is to bind a Current Desktop image and an input event to the **same authorized window**. This would be a stronger capability than today's best-effort visual interaction. A fast geometry recheck followed by global input still leaves time for another window to cover the target.

The 2026-12-16 review of Umbriel 1.0.0 and wlroots 0.20.2 identified three gaps. [wlroots](https://gitlab.freedesktop.org/wlroots/wlroots/) is a compositor library, not a desktop service. Other compositors must be probed independently, including those using the same library.

| Observed interface | Missing guarantee |
| --- | --- |
| [wlr foreign-toplevel](https://wayland.app/protocols/wlr-foreign-toplevel-management-unstable-v1) v3 reports titles, app IDs and state and accepts activation requests. `ext_foreign_toplevel_list_v1` supplies a separate identifier. | Neither proves process ownership. Titles, client-supplied IDs and creation order cannot join the two handles reliably. |
| `ext_foreign_toplevel_image_capture_source_manager_v1` and `ext_image_copy_capture_manager_v1` can capture an individual surface. | Buffer dimensions, transform and presentation time do not give the final logical content rectangle. Output membership and `set_rectangle` do not locate the window. |
| `zwlr_virtual_pointer_manager_v1` v2 and `zwp_virtual_keyboard_manager_v1` expose virtual devices. | Device creation proves neither authorization nor event delivery. The compositor still controls focus, grabs, constraints and hit testing. |

An earlier native-only design would have used DSH application consent for repeated window captures without a picker on each frame, with separate approval for system input. A freely bindable Wayland global cannot enforce that policy. The [isolated IPC experiment](../tests/fixtures/README.md#umbriel-ipc-prototype) informs the design but is not a production backend. Do not pair windows by image similarity, probe them by moving the pointer or substitute accessibility bounds for authoritative geometry.

## Proposal: a mediated window session

**Not implemented.** Prefer a versioned desktop portal session backed by the compositor. Negotiate capture, input, coordinate units and opaque window, output and seat IDs. Desktop authorization would admit a provider to the session; it would not replace DSH application consent or system-input approval. End the session on revocation, lock, provider exit or disconnect. A compromised driver is outside this trust model; defending against it would require independently verifiable Host approvals.

| Transaction | Desktop responsibility |
| --- | --- |
| Bind | Associate a window with a unique application using verified UID, `pidfd` or PID plus start time, launch scope or cgroup. Account for helpers, Flatpak, Snap and child processes. Reject uncertain ownership. |
| Capture | Return the image, generation, content rectangle and reversible mapping from the same presentation state. Exclude shadows and non-content borders. Start with a single linear transform; split mixed-scale captures or reject them rather than guessing. |
| Track | Include owned popups and transients. Invalidate affected evidence on movement, resize, remap, occlusion, replacement or closure. Reusing a PID or title cannot revive a frame. |
| Dispatch | In one compositor transaction, recheck the grant, window, generation, content point, visibility, seat and required foreground state, then route the event or return `WINDOW_CHANGED` or `WINDOW_NOT_FOCUSED`. Distinguish client-directed events from system input. Cancel only owned synthetic state; report uncertain effects separately from denial, unavailability and dispatch. |

### Implementation order

1. Specify the state machine, errors, cancellation and timeouts. Test stale frames, overlapping windows, popups, PID reuse, focus changes, held user keys and disconnection against a reference service before exposing a tool.
2. Prototype a Portal backend in Umbriel. Keep private IPC behind the desktop boundary. A compositor can associate its own handles without first modifying wlroots; request upstream hooks if frame-bound geometry or atomic dispatch cannot be implemented there.
3. Discuss the contract with upstream Portal and Wayland projects. Require two independent implementations to pass the same tests before adding a generic Rust client. Any external adapter must be explicitly configured, authenticate its endpoint and negotiate capabilities. Do not run a command based on a desktop name.
4. Treat XWayland separately: shared connections and client-supplied `_NET_WM_PID` need a trusted X server mapping. A complete X11 session has a different trust model; evaluate XRes and Composite/Damage without claiming equivalent isolation.

## Desktop investigation queue

These are leads for version-specific investigation, not pass results. Use the [graphical acceptance procedure](../tests/fixtures/README.md#graphical-acceptance) for each combination.

| Target | Question to resolve |
| --- | --- |
| [Umbriel](https://github.com/noctalia-dev/xdg-desktop-portal-umbriel) | Can the reference backend supply frame-bound geometry? The sampled Portal lacked RemoteDesktop injection. |
| Sway and [xdg-desktop-portal-wlr](https://github.com/emersion/xdg-desktop-portal-wlr) | Which protocols and source types does the actual session expose? ScreenCast does not imply RemoteDesktop. |
| [GNOME / Mutter](https://github.com/GNOME/xdg-desktop-portal-gnome) and [KDE / KWin](https://github.com/KDE/xdg-desktop-portal-kde) | Test each backend independently for window selection, focus and device grants without assuming wlr protocols. |
| [niri](https://niri-wm.github.io/niri/Screencasting.html) | Check GNOME Portal routing and invalidation when a shared source changes. |
| [Hyprland](https://wiki.hypr.land/Hypr-Ecosystem/xdg-desktop-portal-hyprland/) | Check mixed Portal routing, floating windows and multi-output scaling. |
| Complete [X11 / EWMH](https://specifications.freedesktop.org/wm-spec/latest/) | Check partial WM support, active-window races, duplicate titles, GTK/Qt clients and output layout. |
