// Saying why a queued task waits when the machine that would run it has every slot taken.
// The Mac app's BusyBlock says the same.

import type { BusyBlock } from './types';

/** "a task waiting for your approval", "2 running tasks", "1 running task and 1 waiting for your approval". */
export function holdersText(b: BusyBlock): string {
	const waiting = b.holders.filter((h) => h.waiting_on_you).length;
	const running = b.holders.length - waiting;
	const parts = [running ? (running === 1 ? '1 running task' : `${running} running tasks`) : '', waiting ? (waiting === 1 && !running ? 'a task waiting for your approval' : `${waiting} waiting for your approval`) : ''].filter(Boolean);
	return parts.join(' and ');
}

/** "Waiting for a free slot on <machine>: 1 of 1 busy (a task waiting for your approval)". */
export function busyText(b: BusyBlock): string {
	const where = b.machines > 1 ? `${b.machine} and the other ${b.machines - 1 === 1 ? 'machine' : `${b.machines - 1} machines`} that could run it` : b.machine;
	const held = holdersText(b);
	return `Waiting for a free slot on ${where}: ${b.busy} of ${b.slots} busy${held ? ` (${held})` : ''}.`;
}
