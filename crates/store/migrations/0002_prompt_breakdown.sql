-- 0002_prompt_breakdown.sql (D140): estimated prompt-token breakdown for chat records.
ALTER TABLE requests ADD COLUMN prompt_tokens_router INTEGER;
ALTER TABLE requests ADD COLUMN prompt_tokens_merged_tools INTEGER;
ALTER TABLE requests ADD COLUMN prompt_tokens_client INTEGER;
