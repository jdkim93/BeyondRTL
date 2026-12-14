# SiliconWorks design workspace

The project root contains `siliconworks/project.json` (legacy projects use `project.json`), `rtl/` and `rdl/`.

**Design intent comes from project.json**, including Function Notes and requirements. Implement unspecified details freely. When a requested change alters the intent, update the specification first, then implement it in RTL. A mismatch in existing RTL alone does not redefine the specification.

**Synchronize implementation details only when requested.** RTL work can proceed independently between imports. For RTL-to-design updates, SiliconWorks derives ports, connections and Trace paths from the top source. When starting from external RTL without a specification, its behavior can inform the initial design.

- [SiliconWorks CLI](instructions/siliconworks-cli.instructions.md) covers read-only RTL and RDL comparison, search, saved references, register lookup and bit-level Trace.
- [Design data](instructions/design-data.instructions.md) describes the saved structure, notes and IDs.
- [RTL attributes](instructions/rtl.instructions.md) link Logic Blocks and Signal Groups by permanent ID. Either side can be renamed independently.
- **Registers** — See [SystemRDL](instructions/rdl.instructions.md) and [Golden document properties](instructions/rdl-golden.instructions.md).

SiliconWorks refreshes these six guides on project open. Keep custom rules in separate files such as `.github/instructions/rtl-coding-style.instructions.md`.

## Optional design queries
The CLI reads the last saved JSON. In PowerShell, use the installed executable path in place of `$env:SILICONWORKS_EXE` if unset.

```powershell
& $env:SILICONWORKS_EXE inspect . | Out-String
& $env:SILICONWORKS_EXE validate . | Out-String
& $env:SILICONWORKS_EXE inspect . 'INSTANCE_PATH' | Out-String
& $env:SILICONWORKS_EXE connections . 'PORT_PATH' | Out-String
& $env:SILICONWORKS_EXE trace . 'FROM_PORT' 'TO_PORT' | Out-String
```

Use the returned paths or keys. `connections` shows direct wiring. `trace` follows influence, including possible paths through black boxes. Omit the destination for all reachable ports. Empty signal groups exist only in the design data. `validate` checks the saved project or a draft JSON file. These commands do not synchronize files.
