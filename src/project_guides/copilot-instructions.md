# SiliconWorks design workspace

Open this folder as the workspace root. The saved design is `siliconworks/project.json` (older projects may keep `project.json` at the root). Human and agent edits share this file. RTL sources live in `rtl/`, SystemRDL sources in `rdl/`. The design owner chooses when to import or reconcile sources in SiliconWorks.

## Find a design element
1. Inspect the root to list occurrences. Inspect a specific occurrence for ports, function notes, verification notes and referenced register fields.
2. Query direct connections for a driver or receiver. For transitive influence use trace, which uses the same engine as the Trace tab. An Incomplete edge means conservative propagation at an unfinished branch. A reachable output alone does not establish behavior under a specific stimulus.
3. Read [the design data guide](instructions/design-data.instructions.md) for the stored fields and ID relationships.

## Read-only commands
Run the same SiliconWorks executable used to open this project. Its filename/location depends on installation; use the absolute path supplied by the user or SILICONWORKS_EXE if set. On Windows, if SiliconWorks is open, PowerShell Get-Process can locate the running SiliconWorks* process by its Path; verify its executable before running it. Never download or substitute an unrelated executable. In PowerShell, for example, with SILICONWORKS_EXE pointing to the executable:
```powershell
& $env:SILICONWORKS_EXE inspect . | Out-String
& $env:SILICONWORKS_EXE validate . | Out-String
& $env:SILICONWORKS_EXE inspect . 'INSTANCE_PATH' | Out-String
& $env:SILICONWORKS_EXE connections . 'PORT_PATH' | Out-String
& $env:SILICONWORKS_EXE trace . 'FROM_PORT' 'TO_PORT' | Out-String
```
Use returned paths or opaque keys verbatim. Omit TO_PORT for all reachable ports. Each command reads the saved JSON, writes one JSON result to stdout and returns a nonzero exit code on error. Use the last saved project for these queries. Save pending diagram edits before using the CLI to check them.

## Editing the shared project
Re-read the latest JSON before each change. Keep existing IDs, note targets, layouts, bindings and review data. Make minimal edits. Prepare and validate the complete JSON before replacing the file; prefer writing a temporary sibling then atomically replacing it. Coordinate conflicting edits with the user. Follow [RTL instructions](instructions/rtl.instructions.md) and [RDL instructions](instructions/rdl.instructions.md) for source generation.
