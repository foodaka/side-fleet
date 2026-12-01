// POST /api/contact {name, email, message, company}: forwards the website's contact form to
// Telegram, the same chat as feedback from the app. Only the site itself posts here, so there's
// no CORS. `company` is a honeypot: people never see it, so a filled one is a bot and gets a
// quiet 200.

const EMAIL = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

export default async function handler(req, res) {
	if (req.method !== 'POST') {
		res.setHeader('Allow', 'POST');
		return res.status(405).json({ error: 'Method not allowed' });
	}
	const body = typeof req.body === 'object' && req.body ? req.body : {};
	const name = String(body.name ?? '').trim().slice(0, 120);
	const email = String(body.email ?? '').trim();
	const message = String(body.message ?? '').trim();
	if (body.company) return res.status(200).json({ ok: true });
	if (!EMAIL.test(email) || email.length > 254) return res.status(400).json({ error: 'Enter a valid email address so we can reply.' });
	if (!message) return res.status(400).json({ error: 'Write a message first.' });
	if (message.length > 4000) return res.status(400).json({ error: 'Keep it under 4,000 characters.' });

	const { TELEGRAM_BOT_TOKEN: token, TELEGRAM_CHAT_ID: chat } = process.env;
	if (!token || !chat) return res.status(503).json({ error: "The contact form isn't set up yet. Try again soon." });

	const where = [req.headers['x-vercel-ip-city'], req.headers['x-vercel-ip-country']].filter(Boolean).map(decodeURIComponent).join(', ');
	const about = [name && `Name: ${name}`, `Email: ${email}`, where && `From: ${where}`].filter(Boolean);
	const text = ['Sidefleet contact form', message, '', ...about].join('\n');
	try {
		const r = await fetch(`https://api.telegram.org/bot${token}/sendMessage`, {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ chat_id: chat, text, disable_web_page_preview: true }),
		});
		if (!r.ok) throw new Error(`Telegram ${r.status}`);
	} catch (e) {
		console.error('contact:', e.message);
		return res.status(502).json({ error: 'Something went wrong. Try again in a minute.' });
	}
	return res.status(200).json({ ok: true });
}
