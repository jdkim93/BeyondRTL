---
applyTo: 'siliconworks/project.json,project.json'
---
# Reading and editing the design data

At each sheet, instances is an object keyed by occurrence ID. Read instances[ID].definition, then definitions[definition ID] for kind and ports. Match an endpoint using BOTH instance ID and port ID. A reused definition has several distinct occurrences. modules is the library of sheets referenced through a definition's rtl_type.

For example, to find the driver of regs.wr_en, find the occurrence named regs, find wr_en in its definition's ports, then find the connections entry whose to equals that pair. Its from identifies the driver. Follow the same steps in reverse for receivers. Each wire maps width consecutive bits from source_lsb (default 0) to receiver bit 0. The offset is local to the source port. For imported port fragments, rtl_span gives the original port name and start bit. Use the CLI across hierarchy boundaries.

Occurrence-specific notes live under notes[instance ID].functions and .checks; each entry has title and body. For nested occurrences follow the parent's notes.children map. Body parts can contain text, pending function references or typed references. Rdl references identify items in rdl.sources[].items by ID; inspect path, address, msb/lsb, access and reset. Resolve references by ID before using their display labels.

logic_blocks[host ID] records members and interface bindings on the same sheet. The displayed $ prefix is supplied by the view. A logic group does not create a new RTL instance scope. groups describes signal bundles. review and layout describe presentation. rtlReview stores comparisons used during reimport.

HSR annotations on the root drawing are stored in hsr. On a nested occurrence its owning notes entry carries hsr beside children. Each criterion records criterion, evidence, satisfied and notes. An attached verification note uses its root-relative module path, owner instance ID and note_id. Preserve these IDs when renaming or reordering notes. Related module or port references use local sheet IDs and are drawn as dashed associations.

Keep existing IDs stable when renaming. Allocate new IDs from the sheet's next_id and advance it beyond every new ID. Give each new instance a valid definition and layout entry. Every connection needs existing ports, output to input, positive compatible width and a single driver per sink. Preserve unseen data and occurrence-specific notes when changing a shared definition. Run validate on the project directory or draft JSON file. Errors include JSON field locations. Incomplete items are advisory. Use inspect to re-read the result.
