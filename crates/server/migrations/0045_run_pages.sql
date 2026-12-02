-- HTML pages an agent showed the user (its show_html tool: a mockup, a chart, a
-- report). Stored apart from run_events so event replay stays small; the tool
-- result refers to its page by id. Served as text for the page to put in a
-- sandboxed frame, never as HTML from this origin.
CREATE TABLE run_pages (
    id uuid PRIMARY KEY,
    run_id uuid NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    title text NOT NULL,
    html text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX run_pages_run_idx ON run_pages (run_id);
