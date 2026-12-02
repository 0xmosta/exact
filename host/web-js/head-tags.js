// A view's `head` as tags in a page's `<head>` (LLP 1048.003 D1): the one rule a render writes (render.mjs
// `crawled`) and the runtime keeps as the page moves (document.js `publish`), so a moved page's head is the head a
// render of its view has. page.rs `head_tags` and the wasm host's document-glue.js `headTags` are held to it by
// host/web/src/head_cases.tsv.

/** `url` if it navigates (document_url.rs `navigable`), under the app's mount (`mounted`, where it has one) and
 * absolute against the manifest's `origin` (page.rs `absolute`); else null. */
function crawlable(url, origin, mounted) {
  url = url.replace(/^[\0- ]+|[\0- ]+$/g, '').replace(/[\t\n\r]/g, '');
  try { if (!['http:', 'https:', 'mailto:', 'tel:'].includes(new URL(url, 'https://render.invalid/').protocol)) return null; } catch { return null; }
  if (mounted) url = mounted(/^[?#]/.test(url) ? '/' + url : url);
  if (!origin || /^[a-z0-9+.-]+:/i.test(url) || url.startsWith('//')) return url;
  return origin.replace(/\/+$/, '') + (url.startsWith('/') ? '' : '/') + url;
}

/** The tags in a render's order, each `[key, name, value]`: `<meta key="name" content="value">`, and the canonical
 * `<link rel="canonical" href="value">`. `head` holds the active head's `description`, `robots`, `canonical` and
 * `image`, an empty one being none; `title` is the page's and `name` the app's. `og:url` is the canonical, else
 * `location`, the page's address under its mount, where the manifest gives an origin. */
export function headTags(head, title, name, location, origin, mounted) {
  const url = v => v ? crawlable(v, origin, mounted) : null;
  const description = head.description || null, canonical = url(head.canonical), image = url(head.image);
  return [
    ['name', 'description', description], ['name', 'robots', head.robots || null], ['rel', 'canonical', canonical],
    ['property', 'og:type', 'website'], ['property', 'og:site_name', name], ['property', 'og:title', title],
    ['property', 'og:description', description], ['property', 'og:url', canonical ?? (origin ? crawlable(location, origin) : null)],
    ['property', 'og:image', image], ['name', 'twitter:card', image ? 'summary_large_image' : 'summary'],
    ['name', 'twitter:title', title], ['name', 'twitter:description', description], ['name', 'twitter:image', image],
  ].filter(tag => tag[2] != null);
}
