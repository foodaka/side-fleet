import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import {
	PAGE_CSP,
	framedHtml,
	htmlTitle,
	isHtmlDocument,
	isHtmlLang,
	isPreviewableHtml,
	pageSize,
	utf8Bytes
} from './html.ts';
import { htmlText, isHtml } from './diff/preview.ts';

describe('isHtmlLang & isPreviewableHtml', () => {
	it('accepts html and htm fence languages regardless of case or fence metadata', () => {
		assert.equal(isHtmlLang('html'), true);
		assert.equal(isHtmlLang('HTML'), true);
		assert.equal(isHtmlLang('htm'), true);
		assert.equal(isHtmlLang('  html title="prototype.html" '), true);
		assert.equal(isHtmlLang('tsx'), false);
		assert.equal(isHtmlLang('xml'), false);
		assert.equal(isHtmlLang(''), false);
		assert.equal(isHtmlLang(undefined), false);
	});

	it('only marks blocks with HTML markup as previewable', () => {
		assert.equal(isPreviewableHtml('html', '<!doctype html><h1>Hi</h1>'), true);
		assert.equal(isPreviewableHtml('html', '<button>Save</button>'), true);
		assert.equal(isPreviewableHtml('html', 'just plain text'), false);
		assert.equal(isPreviewableHtml('ts', '<div>not html lang</div>'), false);
	});
});

describe('isHtmlDocument', () => {
	it('identifies full HTML documents and prototypes for auto-preview', () => {
		assert.equal(isHtmlDocument('<!DOCTYPE html>\n<html><body><h1>App</h1></body></html>'), true);
		assert.equal(isHtmlDocument('\uFEFF  <!doctype html><p>Hi</p>'), true);
		assert.equal(isHtmlDocument('<html lang="en"><head></head></html>'), true);
		assert.equal(isHtmlDocument('<style>body{margin:0}</style><body>Hi</body>'), true);
	});

	it('leaves small snippets in code mode by default', () => {
		assert.equal(isHtmlDocument('<button class="primary">Save</button>'), false);
		assert.equal(isHtmlDocument('<style>.card { padding: 12px; }</style>'), false);
		assert.equal(isHtmlDocument('<div class="grid"><span>Item</span></div>'), false);
	});
});

describe('htmlTitle', () => {
	it('extracts and cleans <title> text, falling back when absent or empty', () => {
		assert.equal(htmlTitle('<html><head><title>Pricing &amp; Plans</title></head></html>', 'proto.html'), 'Pricing & Plans');
		assert.equal(htmlTitle('<TITLE>\n  Checkout   Prototype \n</TITLE>', 'HTML'), 'Checkout Prototype');
		assert.equal(htmlTitle('<title>   </title><h1>Hi</h1>', 'proto.html'), 'proto.html');
		assert.equal(htmlTitle('<h1>No title tag</h1>', 'HTML'), 'HTML');
		assert.equal(htmlTitle(`<title>${'a'.repeat(200)}</title>`, 'HTML').length, 120);
	});
});

describe('framedHtml & sizes', () => {
	it('injects the sandbox CSP after the doctype', () => {
		const out = framedHtml('<!doctype html><h1>Hi</h1>');
		assert.ok(out.startsWith(`<!doctype html><meta http-equiv="Content-Security-Policy" content="${PAGE_CSP}">`));
		assert.ok(out.endsWith('<h1>Hi</h1>'));
		assert.ok(PAGE_CSP.includes("connect-src 'none'"));
	});

	it('formats byte sizes cleanly', () => {
		assert.equal(pageSize(12), '1 KB');
		assert.equal(pageSize(5833), '6 KB');
		assert.equal(pageSize(1_150_000), '1.1 MB');
		assert.equal(utf8Bytes('héllo'), 6);
	});
});

describe('diff HTML preview helpers', () => {
	it('recognises .html and .htm paths', () => {
		assert.equal(isHtml('prototype.html'), true);
		assert.equal(isHtml('docs/MOCKUP.HTM'), true);
		assert.equal(isHtml('README.md'), false);
		assert.equal(isHtml('page.html.txt'), false);
	});

	it('returns whole HTML text for modified and added files, and null for deleted ones', () => {
		const modified = {
			path: 'proto.html',
			old_path: null,
			status: 'modified' as const,
			additions: 1,
			deletions: 1,
			patch: '@@ -1 +1 @@\n-<h1>Old</h1>\n+<h1>New</h1>\n',
			omitted: null,
			text: '<!doctype html><h1>New</h1>\n'
		};
		assert.equal(htmlText(modified, null), '<!doctype html><h1>New</h1>\n');

		const added = {
			path: 'mockup.htm',
			old_path: null,
			status: 'added' as const,
			additions: 2,
			deletions: 0,
			patch: '@@ -0,0 +1,2 @@\n+<!doctype html>\n+<h1>Mockup</h1>\n',
			omitted: null
		};
		assert.equal(
			htmlText(added, { hunks: [], oldText: [], newText: ['<!doctype html>', '<h1>Mockup</h1>'] }),
			'<!doctype html>\n<h1>Mockup</h1>\n'
		);

		assert.equal(htmlText({ ...modified, status: 'deleted' }, null), null);
		assert.equal(htmlText({ ...modified, path: 'README.md' }, null), null);
	});
});
