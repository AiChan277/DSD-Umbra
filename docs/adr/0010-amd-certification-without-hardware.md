# ADR-0010: Milestones Close Without AMD Hardware ("Not Certified for AMD")

- **Status**: Accepted
- **Date**: 2026-12-18
- **Spec Reference**: AGENTS.md R-15; `docs/ARCHITECTURE.md` 6.1.1 (GV-1 to GV-10) and 15.1;
  ADR-0006

## Context

R-15 requires every GPU test and gate to run on NVIDIA, AMD and Intel, on DX12 and Vulkan, and
says a milestone with an AMD row "pending hardware" is not closed. The developer laptop has an
NVIDIA GeForce RTX 5060 Laptop GPU and an Intel integrated GPU. There is no AMD GPU, and the
Licensor has no budget to buy one.

M2 was closed on 2026-12-11 with the flag "not certified for AMD hardware, no test unit" as a
one-off decision. On 2026-12-18 the Licensor made this the rule for the whole programme.

## Decision

1. Every milestone (M3 to M9) closes with its AMD rows marked **"not certified for AMD hardware,
   no test unit"** when no AMD GPU is available. The milestone report states this flag in its
   vendor-matrix section.
2. Vendor neutrality itself is unchanged and stays normative: GV-1 to GV-10 still hold.
   - No vendor branch in WGSL or in the render graph.
   - Only optional features with tested fallbacks.
   - Parity and golden tests on NVIDIA, Intel and WARP.

   AMD correctness rests on these rules and on WARP (a pure WebGPU-limits software adapter), not
   on a run.
3. The AMD rows stay open in each report. When an RDNA 2 or newer GPU becomes available (discrete
   or Radeon 680M/780M), the vendor-matrix steps of every closed milestone are run on it, and the
   results replace the flag.
4. The agent no longer asks the Licensor about AMD at each milestone close; it applies this ADR.

## Consequences

* R-15's closing condition reads together with this ADR: "pending hardware" blocks a close only
  when an AMD unit exists and was not used.
* Driver-specific AMD defects (for example subgroup size 64 or storage-texture quirks) can reach
  users before they are seen in testing. Mitigation: GV-3 and GV-4 forbid exactly those
  assumptions, and the device-loss recovery of GV-9 applies.
* `docs/STATUS.md` keeps one deviation row for R-15 that points here.
