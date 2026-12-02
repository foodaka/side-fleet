// Which calls to action blog readers use, as Vercel Web Analytics events. The same
// event names as page.js on the home page, with `where` saying which part of which post.
document.addEventListener('click', (e) => {
	const el = e.target.closest('a');
	if (!el || !window.va) return;
	const part = el.closest('header') ? 'nav' : el.closest('.post-cta') ? 'cta' : el.closest('footer') ? 'footer' : 'body';
	const where = `blog ${part}: ${location.pathname.replace(/\.html$/, '')}`;
	if (el.hostname === 'app.sidefleet.xyz') window.va('event', { name: 'Sign in click', data: { where } });
	else if (el.hostname === 'github.com' && el.pathname.endsWith('.dmg')) window.va('event', { name: 'Mac download', data: { where } });
	else if (el.hostname === 'github.com') window.va('event', { name: 'GitHub click', data: { where } });
	else if (el.getAttribute('href') === '/#demo') window.va('event', { name: 'Demo click', data: { where } });
});
