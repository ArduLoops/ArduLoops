-- An archived chat leaves the chat list and its board's list, and keeps its messages and cards.
-- A message sent in it brings it back.
ALTER TABLE ai_chat ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
