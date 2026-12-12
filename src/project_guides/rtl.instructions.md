---
applyTo: 'rtl/**'
---
# RTL generation
Read the saved design and inspect the target occurrence. Follow its ports, widths, hierarchy, function notes and resolved register references. Check direct wiring with connections and wider influence with trace. Resolve unclear behavior with the design owner. Keep real module reuse and instance-specific intent; the $ boundary of a virtual logic group alone does not create an RTL module.

Write the agreed Verilog/SystemVerilog sources under rtl/. Preserve existing source organization and module interfaces unless the design change requires edits. Review generated RTL through File → Import RTL… by selecting the top-level .v or .sv file and inspecting its comparison preview.

## Project RTL coding rules
<!-- Design owner: add clock/reset conventions, naming, synthesizable constructs and formatting rules here when agreed. -->
