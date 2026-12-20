# PLAN-044: AutoLens 区域/结构采集与混合 BM25 + 向量 RRF 记忆引擎

> 状态：done · 归属：Design 35 · 工作树：`D:\autostack\.worktree-plan-044` (`plan-044`)

## 目标

1. **`src/hybrid_memory.rs`**：
   - 零外部依赖 128-dim 确定性双语语义向量器 `LocalSemanticEmbedder`（精确双语词 + ASCII 3/4-gram + CJK unigram/bigram + 12 组中英概念桥 + FNV-1a 符号哈希 + L2 归一化）；
   - 可选 OpenAI 兼容 HTTP `/v1/embeddings` 配置 `EmbeddingProviderConfig`（不可达时自动回退本地向量器）；
   - `cosine_similarity`、`HybridSearchMode`、`MemorySourceKind` (`Page | Clip | Highlight | LensRegion`)、`HybridSearchHit`、`RelatedDocHit` 与 `rrf_fuse` (`k=60, w_bm25=0.55, w_vec=0.45`)。
2. **`src/page_memory.rs`**：
   - 扩展 `MemoryDocument` 支持 `embedding: Vec<f32>` 与 `source_kind: MemorySourceKind`（`#[serde(default)]` 向后兼容，加载旧索引自动回填向量）；
   - 新增 `index_typed_document`、`search_hybrid`、`find_related`、`docs`，严格保留 InPrivate 与敏感 URL 排除；保持现有 `search` 接口兼容。
3. **`src/autolens.rs`**：
   - `LensRegion`、`LensCapabilityReport`（离线诚实报告 `live_ocr: false`）、`LensContextSnapshot`；
   - `extract_lens_context`（标题 H1..H4、链接、代码块语言与正文、双语关键词、摘要、真实 SHA-256 `source_hash`）；
   - `capture_lens_region`（校验宽高 > 0、生成带标注 SVG 快照到 `storage_dir/lens/<capture_id>.svg`）；
   - `build_lens_notes_payload`（产出符合 `notes.fpack/1` 的 `producer="lens"` 来源快照，`locator.kind="region"` + 附件路径/文件名）。
4. **`src/browser_shell.rs` + `src/workspace_ux.rs` + `src/mcp_server.rs`**：
   - 升级 `submit_copilot_prompt` 与命令面板 `knowledge_rows` 使用 `search_hybrid(..., HybridSearchMode::Hybrid)`；
   - `clip_active_page` 使用 `MemorySourceKind::Clip` 索引；
   - 新增 `lens_extract_active_context`、`lens_capture_active_region`、`search_hybrid_memory`、`related_memory_for_active_page` 与 `cmd:lens_extract`；
   - 新增 4 个 MCP 工具：`memory_hybrid_search`、`memory_related_docs`、`lens_capture_region`、`lens_extract_context`（总计 **46** 个 MCP 工具）。

## 验收清单

- [x] 中英跨语言检索（`"密码安全"` → `"Credential Vault"`、`"split pane"` → `"双栏分屏指南"`）与形态学近似检索（`"authenticating"` → `"authentication"`）通过。
- [x] `Hybrid` / `Bm25Only` / `VectorOnly` 与 `find_related` 正常工作；InPrivate 与敏感 URL 仍被严格排除。
- [x] AutoLens 区域采集产出 SVG 与 `producer="lens"` 有效 `notes.fpack/1` 载荷，并诚实报告 `live_ocr == false`。
- [x] 46 个 MCP 工具完整注册且新增 4 工具可执行。
- [x] `lib`、`plan044`、`bin` 全绿（0 warnings in `auto-scape`）。

## 验证结果

- `cargo test --lib`: **59 passed, 0 failed** (0.42s, 0 warnings in `auto-scape`)
- `cargo test --test autoscape_plan044_autolens_and_hybrid_memory`: **2 passed, 0 failed** (0.03s)
- `cargo build --bin auto-scape`: exit 0, **0 warnings in `auto-scape`**
- 已更新 `docs/design/strategy/ase-m0-delivery-roadmap.md` 至 `r28` 及 `docs/plans/.next-id` 至 `045`。
