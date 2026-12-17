-- On a root run: a short topic for the thread, written by its agent when the task starts.
-- Null until then (and for short messages, which are their own topic).
ALTER TABLE runs ADD COLUMN title text;
