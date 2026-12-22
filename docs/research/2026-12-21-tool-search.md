# Tool search across billions of tools

*2026-12-21*

## Question

The MCP surface exposes every non-standard thing (and the standardised models) as MCP tools.
Provider modules are wasm plugins that install from git repos — anyone can publish one;
millions of plugins could expose billions of tools. How should the agent find the right tool?

## Findings

- **The person's requirement (2026-12-21).** A dedicated MCP tool — `search_tool(query)` — that
  combines **full-text search** over tool definitions and related provider text with
  **semantic search** over the same data, "using the best algorithm for that — the one the
  Pinecone guys used … it also has an improved version which is better, use that". Result:
  the agent sends `search_tool("screen recorder")` and gets the relevant tools.
- **"The Pinecone guys' algorithm" = HNSW.** Pinecone's HNSW article calls Hierarchical
  Navigable Small World graphs "among the top-performing indexes for vector similarity
  search". HNSW is graph-based approximate nearest-neighbour search; its weak spot is memory
  (each vector's graph links live in RAM).
- **The improved version = Vamana (DiskANN) / NSG.** The DiskANN paper's abstract: "a new
  algorithm called Vamana which can generate graph indices with smaller diameter than NSG and
  HNSW". Its benchmarks: NSG and Vamana outperform HNSW; Vamana outperforms both. Vamana is a
  flat graph (no hierarchy) designed to be memory-mapped from SSD — an in-memory mode exists
  too. NSG ("Navigating Spreading-out Graph", Fu et al. 2017) is the earlier step between
  HNSW and Vamana.
- **Full-text** is a solved, local thing: SQLite FTS5 with BM25 ranking. Same database as
  everything else (D20, D24).
- **Pinecone's own 2026 indexing** (RaBitQ, PQFS, IVF) is about their hosted scale; locally
  the HNSW family is the fit. (Not a blocker — recorded for context.)
- A hybrid needs a merge step: full-text hits and vector hits have different scores — use
  rank fusion or a weighted blend (open — Q48).

## What it means for atomic-router

- One MCP tool, `search_tool(query)`, is the only search entry: hybrid over the tool
  definitions (plus provider text: name, description, tags).
- Semantic index: Vamana/DiskANN-style graph index (the improved HNSW), memory-mappable, so
  the index can be big and still local (D28).
- Full-text: SQLite FTS5 (BM25) over the same documents.
- Embeddings: which model produces the vectors is open (Q47).
- Plugin install from git repos is the other half of "infinite" (D29); what a plugin repo
  looks like is Q46.

## Sources

- <https://www.pinecone.io/learn/series/faiss/hnsw/>
- <https://papers.neurips.cc/paper/9527-rand-nsg-fast-accurate-billion-point-nearest-neighbor-search-on-a-single-node.pdf> (DiskANN / Vamana)
- <https://www.tigerdata.com/learn/hnsw-vs-diskann>
- <https://www.pinecone.io/learn/pinecone-indexing-algorithms/> (2026-06)
