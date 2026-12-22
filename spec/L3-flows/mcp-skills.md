# Flow — Skills over MCP (the router as a skill store)

- **Trigger.** An MCP client asks for the skills the router has — its own bundled skills and
  the ones provider plugins bundle.
- **Preconditions.** The MCP server declares the `resources` capability and the
  `io.modelcontextprotocol/skills` extension (D41).

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (MCP client)
    participant M as mcp
    participant Cat as catalog

    A->>M: skills/list
    M->>Cat: all skill entries — router-bundled + provider-bundled
    Cat-->>M: SKILL.md frontmatter + file manifests
    M-->>A: skills, each with a skill:// URI
    A->>M: resources/read(skill://code-review/SKILL.md)
    M-->>A: the SKILL.md body
```

## Annotations

- A skill is the standard Agent Skills directory: `SKILL.md` (name, description + body) and
  optional supporting files; the router serves it through the standard MCP Skills extension
  (SEP-2640): `skills/list`, `skills/get`, `resources/read` (D41).
- The router bundles a small set of its own skills, and the MCP server's **`instructions`**
  field tells every connecting agent they exist and to read them first (D47).

## Open

- Which skills the router bundles, and how an agent is nudged to use them — Q64.
