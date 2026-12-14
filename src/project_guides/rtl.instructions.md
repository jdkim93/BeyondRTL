---
applyTo: 'rtl/**'
---
# RTL and SiliconWorks

Follow the intent in [project.json](design-data.instructions.md). Update changed requirements there first. Choose implementation details freely and synchronize structure on request. A virtual Logic Block does not require an RTL module.

## Associations for RTL import
- Put `siw_block` before each participating continuous assignment or always process, including inside generate blocks. Repeat the local block name without the display prefix `$`. Untagged logic is grouped by connectivity.
- Put `siw_group` on each participating port or net. A named instance connection can override the group for that connection. A group is identified by its name and pair of blocks, and may include signals in both directions.
- Copy the object's JSON `siw_id` into `siw_block_id` or `siw_group_id` beside the name. Reuse the same ID across its statements or members and keep it through renames. A rename on one side needs no immediate edit on the other. IDs are nonempty strings unique per kind within a sheet. Ordinary ports, wires and module instances have no such ID. Without an ID, matching uses names.

```systemverilog
module control (
    (* siw_group = "ctrl", siw_group_id = "g_ctrl_01" *) input logic valid,
    (* siw_group = "ctrl", siw_group_id = "g_ctrl_01" *) input logic ready,
    input logic clk, output logic grant
);
    logic fire;
    (* siw_block = "decode", siw_block_id = "b_decode_01" *) assign fire = valid & ready;
    (* siw_block = "decode", siw_block_id = "b_decode_01" *) always_ff @(posedge clk) grant <= fire;
endmodule
// Connection override inside a parent module
// control u_ctrl((* siw_group = "command", siw_group_id = "g_cmd_02" *) .valid(req), ...);
```

For a requested import, select the top-level .v or .sv file in File → Import RTL. Import defines and include directories can be specified in `siliconworks/defines.f`. SiliconWorks calculates digital influence from the implementation, including cases where a connected input has no effect on a constant output.
