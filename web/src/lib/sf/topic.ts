/** What to call a thread: the topic its agent wrote, else the first line of its first message. */
export function topic(r: { title?: string | null; task: string }): string {
	return r.title || (r.task.split('\n').find((l) => l.trim()) ?? '').trim();
}

const LONG_CHARS = 700;
const LONG_LINES = 10;

/** Whether a first message is long enough to fold, so the conversation under it stays in view. */
export function foldable(task: string): boolean {
	return task.length > LONG_CHARS || task.trim().split('\n').length > LONG_LINES;
}
