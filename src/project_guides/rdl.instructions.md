---
applyTo: 'rdl/**'
---
# SystemRDL generation
Use the agreed register map, byte offsets, widths, field positions, access and reset values from the design. Check referenced fields in rdl.sources[].items. Clarify unspecified semantics. Write the top-level addrmap and any supporting sources in rdl/. For example:
```systemrdl
addrmap fctrl {
    reg {
        field { sw = rw; hw = r; reset = 0; } enable[0:0];
    } ctrl @ 0x0;
};
```
This example defines fctrl.ctrl.enable at bit 0; choose names and values from the actual design. Use File → Import SystemRDL on the top-level file, review changes, then apply and save. Preserve stable source paths and field names where the design permits. Use the imported catalog IDs for regs./fields. note references.

For document-generation properties, defaults and worked examples, follow [Golden SystemRDL authoring rules](rdl-golden.instructions.md).
