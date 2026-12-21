/*
 * What every page of the site shares: the nav's border once scrolled, sections fading in,
 * Vercel Web Analytics events for the calls to action, and the copy buttons.
 */
(() => {
	const $ = (s, r = document) => r.querySelector(s);
	const $$ = (s, r = document) => [...r.querySelectorAll(s)];

	/* ───────── Nav and reveals ───────── */
	const nav = $('.nav');
	const onScroll = () => nav.classList.toggle('scrolled', scrollY > 8);
	addEventListener('scroll', onScroll, { passive: true });
	onScroll();

	const revealer = new IntersectionObserver((entries) => {
		for (const e of entries) if (e.isIntersecting) {
			e.target.classList.add('in');
			revealer.unobserve(e.target);
		}
	}, { rootMargin: '0px 0px -8% 0px' });
	$$('.reveal').forEach((el) => revealer.observe(el));

	/* ───────── Analytics ───────── */
	// Which calls to action people use, as Vercel Web Analytics events. The page is in the
	// event's URL already, so `where` only says which part of it.
	document.addEventListener('click', (e) => {
		const el = e.target.closest('a, [data-copy]');
		if (!el) return;
		const href = el.getAttribute('href');
		const where = el.closest('header') ? 'nav' : el.closest('.hero, .g-hero, .p-hero') ? 'hero' : el.closest('.hosted') ? 'hosted' : el.closest('.plans, .concierge') ? 'pricing' : el.closest('.closing') ? 'closing' : el.closest('footer') ? 'footer' : 'page';
		if (el.dataset.copy) window.va('event', { name: 'Copy command', data: { command: el.dataset.copy.split(' ')[0] === 'curl' ? 'install' : el.dataset.copy.split(' ')[1] } });
		else if (href && href.startsWith('mailto:')) window.va('event', { name: 'Contact click', data: { where, plan: el.dataset.plan || 'other' } });
		else if (href === '#install') window.va('event', { name: 'Install click', data: { where } });
		else if (href === '#demo' || href === '/#demo') window.va('event', { name: 'Demo click', data: { where } });
		else if (el.hostname === 'app.sidefleet.xyz') window.va('event', { name: 'Sign in click', data: { where } });
		else if (el.hostname === 'github.com' && el.pathname.endsWith('.dmg')) window.va('event', { name: 'Mac download', data: { where } });
		else if (el.hostname === 'github.com') window.va('event', { name: 'GitHub click', data: { where } });
	});

	/* ───────── Copy ───────── */
	$$('[data-copy]').forEach((b) =>
		b.addEventListener('click', async () => {
			try {
				await navigator.clipboard.writeText(b.dataset.copy);
			} catch {
				return;
			}
			b.classList.add('ok');
			$('use', b).setAttribute('href', '#i-check');
			setTimeout(() => {
				b.classList.remove('ok');
				$('use', b).setAttribute('href', '#i-copy');
			}, 1400);
		}),
	);
})();
