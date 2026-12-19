# Milestone M3 Report — Edit page and playback

- **Milestone**: M3 — Edit page and playback
- **Status**: In progress. Sections 1 to 6 (tasks, gate output, performance, STATUS changes) are
  written when the M3 Verification Gate runs; this draft holds the M3-PAR checklist (gate row 7).

---

## 7. M3-PAR checklist

Checked against the Resolve 21.1 Reference Manual [RM21], the Resolve 20 Editor's Guide [ED20] and
the Resolve 20 Beginner's Guide, page numbers as printed in the PDFs of `docs/reference/_external/`.

| Item | Resolve | Umbra before | Result |
|---|---|---|---|
| Page shortcuts | Shift+1 Project Manager, Shift+2 Media, Shift+3 Cut, Shift+4 Edit, Shift+5 Fusion, Shift+6 Color, Shift+7 Fairlight, Shift+8 Deliver, Shift+9 Project Settings [RM21 p.21, ED20] | same, except Shift+5 is Stage | Verified. Shift+5 stays a recorded deviation until Composite lands (M6-10, STATUS deviations). |
| Photo page shortcut | none in Resolve 21 | none | Verified: no page key. |
| Photo page keys | ratings 0 to 5, S good, X rejected, Ctrl+[ / ] rotate, Shift+[ / ] flip, Ctrl+R reset, Shift+R remove effects, Ctrl+Shift+R both, Shift+Space effects search, Up/Left next and Down/Right previous photo [RM21 p.580] | not bound | Implemented as `photo.*` commands; remove effects and effects search wait for M6-09. Rejected tag added to `PhotoSettings`. Menu location PAR-PHO-3. |
| Fit to Fill | Shift+F11 [RM21 p.898] | Shift+F11 | Verified. |
| Lift / Extract | no default key documented | ; and ' | Kept; PAR-EDT-10. |
| Delete / Ripple Delete | Delete (Backspace) lifts, Forward Delete (Delete on Windows) ripple-deletes [RM21 p.889, p.942] | Backspace and Delete both lifted | Fixed: Delete ripple-deletes. |
| Roll (U) | U cycles outgoing half, incoming half, centred edit [RM21 p.889, p.902] | toggled roll only | Fixed: U cycles the three states. |
| Trim Start / End | Shift+[ / Shift+] [RM21 p.942, p.1074] | same | Verified. |
| Dynamic Trim | W [RM21 p.732] | not bound | Fixed: W. |
| Select Clips Forward | Y on the current track, Option-Y on all tracks, from the clip under the playhead [RM21 p.889, p.900] | Alt+Y only in a test keymap, missed the clip under the playhead | Fixed: Y and Alt+Y, clip under the playhead included. Direction settled (RM18 p.694 was wrong). Backward (Ctrl+Y, Ctrl+Alt+Y) not implemented. |
| Deselect All | Shift+Command-A deselects edit points too [RM21 p.902] | same since gate 5 tooling | Verified; PAR-EDT-9 closed. |
| Zoom keys | Command-= / Command-- centred on the playhead, Shift+Z toggles fit and the previous zoom [RM21 p.852] | keys right, zoom kept the left edge, Shift+Z only fitted | Fixed: playhead stays in place, Shift+Z toggles. |
| JKL shuttle | repeated L / J up to 64x, K+L / K+J one frame [ED20 p.53] | capped at 32x | Fixed: 64x. Opposite-key behaviour stays PAR-MED-2 (not documented). |
| Other M3-00c keys | Option-V paste attributes, D enable, Command-R retime controls, P cinema viewer, Command-/ loop, Shift+Up/Down markers, Option-X clear In/Out, Command-\ split, N snapping, Command-Shift-L linked selection, E extend edit, A / T / B tools [RM21 p.612 to p.1218] | same | Verified. |

Not checked against a running Resolve: composite modes on 0..1 inputs (M3-09) and the Ripple Delete
collision rule (PAR-EDT-2) are not settled by the manuals and stay open.

Gate watch items seen during M3-PAR: `m2_12_vg_hw_003_300_frames_zero_copy_decode_and_encode` hung
once (55 min) and `vg_med_002_seek_lookahead_vfr_and_pool` failed once (h264_8bit, one seek not
bit-exact) while other GPU tests ran in parallel; both pass alone, each twice.
