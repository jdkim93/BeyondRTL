---
applyTo: 'siliconworks/project.json,rtl/**,rdl/**'
---
# BeyondRTL CLI for design questions

Use the commands relevant to the question. The saved design carries intent. Synchronize files only when requested. The GUI may have unsaved edits. All queries are read-only. Only `analyze --output` creates a new file, and it refuses to replace existing files.

## Compare the implementation with the design
Run from the project root. In PowerShell, replace `$sw` with the installed path or set it as below. Use actual top files and names.

```powershell
$sw = $env:BEYONDRTL_EXE
& $sw diff . --rtl rtl/fctrl.sv --top fctrl | Out-String
& $sw diff . --rtl rtl/fctrl.sv --top fctrl --scope 'fctrl/u_ctrl' --details --limit 20 | Out-String
& $sw diff . --rdl rdl/fctrl.rdl --details | Out-String
```

- RTL comparison uses the GUI import review. Look at warnings, changed scopes and counts before reading individual changes. A scope selects a module definition by name or occurrence path, or a block on its sheet. Reused definitions are counted once. One-sided blocks can stand for multiple port changes. Details include the project object, JSON pointer, incoming observation, previous RTL when available and source metadata where available.
- A baseline belongs to the same relative input path and top. Without one, a difference alone cannot establish who changed the design. Check reviewed and ambiguous entries. Permanent IDs can identify renamed Logic Blocks and Signal Groups. Ordinary names can appear as separate removals and additions. Empty groups have no RTL wires.
- Structural differences can reflect import settings or an older representation. A zero count does not prove functional equivalence. Check source expressions and intent separately. For RDL check `known_source` and affected notes. A new source path adds a map.
- `analyze` and RTL `diff` take a top source file. Both accept `--top NAME`, `--defines FILE` and repeatable `--define NAME[=value]`. Use the project's siliconworks/defines.f when applicable. No implicit SYNTHESIS. Check warnings for unresolved cells or incomplete evidence.

## Explore without importing into the open project

```powershell
& $sw analyze rtl/fctrl.sv --top fctrl --output analysis.json | Out-String
& $sw inspect analysis.json --limit 20 | Out-String
& $sw diff . --analysis analysis.json --details --limit 20 | Out-String
& $sw inspect . --id b_decode_01 --scope 'fctrl' --details | Out-String
& $sw search . overflow --type note | Out-String
& $sw references . 'PORT_KEY' | Out-String
& $sw registers . 'CTRL.EN' | Out-String
& $sw issues . | Out-String
& $sw validate . | Out-String
```

Project arguments accept a folder or a saved design JSON, including an analysis snapshot. Reuse that snapshot for queries without running RTL tools. The --analysis comparison skips review history, later RTL edits and compile warnings. Use --rtl to compare current sources. Use returned paths or quoted occurrence keys, including the leading @. These keys are local to one snapshot. Use `inspect PROJECT INSTANCE` to read notes, ports and child keys. Use `--id` for a persistent siw_id and `--scope` for the owning occurrence when reused. Details include paths or group members.

Search supports `--scope INSTANCE` and types module, logic, port, group, note, hsr, register and field. Registers are global. References reports explicit note and HSR links to an exact path or key, including rdl:ID and verification note keys. Search for free text separately. Issues includes diagnostics, pending references and follow-ups. Validate can read a structurally invalid draft.

## Distinguish wiring from possible influence

```powershell
& $sw connections . 'PORT_KEY' --driver | Out-String
& $sw connections . 'PORT_KEY' --load | Out-String
& $sw trace . 'FROM_KEY' --summary --limit 30 | Out-String
& $sw trace . 'FROM_KEY' 'TO_KEY' --from-bits 7:4 --to-bits 0 --reachable | Out-String
```

Connections follows direct wires and boundaries. Trace uses the saved influence graph. Bit filters use declared indices when available, otherwise zero-based local lanes. Omit --reachable for path evidence. Check uncertain_edges, incomplete_fanin and edge evidence before relying on a result. Black-box paths express possibilities. A missing path can reflect missing information.

For validate and issues, valid describes project structure. Check analysis for per-instance import failures, approximations and active Trace cutoffs. For a From/To query, reachable=null with a nonempty blocked list means the result is inconclusive. Use outcome, blocked and incomplete_fanin together. A known path can coexist with a blocked branch.

Each query returns one JSON object. Exit 1 indicates an error or invalid validation result. Differences alone return 0. Use --limit N and --offset N per list. The pages object reports totals and truncation. New list commands default to 100 rows. Existing commands retain full output unless limited.
