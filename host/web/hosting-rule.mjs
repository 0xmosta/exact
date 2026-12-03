import { existsSync, readFileSync } from 'node:fs';
import { relative, resolve } from 'node:path';
import { acceptsHTML, appDocumentPath } from '../../scripts/origin.mjs';
import { canonical, matchPattern } from '../web-js/route-pattern.js';
import { buildBase } from './generations.mjs';

/** The hosting rule past a file at the path (LLP 1153 D3.2), for a build tree, a wasm build and a published root.
 * `navigation`: the request takes HTML. `routes`: the route table, read only for a navigation, and null when it
 * could not be read. `index`: the directory's own page, where the caller serves one. `file` looks up the root's
 * `/shell.html` and `/404.html`. The answer is a file (a shell with `render`, its route's policy; a miss's page with
 * `status: 404`), or null for nothing. Asked as a server asks (`miss`), it is also `{ status: 503 }` for a route
 * table that could not be read and `{ status: 301, location }` for a page's path spelled with an empty segment.
 * With `renderRequests` the caller renders a `render=request` or `cached` route's page in place of its shell
 * (`serve`), so that shell comes before a directory's page and before `404.html`. With `single` the caller could not
 * parse its route table, and answers as a host with a single fallback page does: the shell for every page, whose
 * client draws the notfound route. */
export function* hostedPage(pathname, { navigation, miss, routes, index, file, renderRequests = false, single = false }) {
  // Only a navigation gets the shell; a dotted last segment is a page only when it is no file's extension or a
  // route matches it (`appDocumentPath`).
  const page = navigation && appDocumentPath(pathname, true);
  // Looked up once, and only where the rule comes to it: a published root's lookup reads the file.
  let shell;
  const shellFile = function* () { return shell === undefined ? (shell = yield* file('/shell.html')) : shell; };
  if (navigation) {
    // A route table that cannot be read is no answer yet (503 when serving), never "no route" (a 404 for a page).
    if (routes === null) return miss ? { status: 503 } : null;
    const at = appDocumentPath(pathname, true, routes) ? matchPattern(routes, canonical(pathname)) : -1;
    // One URL per page: a path with an empty segment redirects to the page's (LLP 1048.000 D11), except a directory's own page.
    const one = '/' + pathname.split('/').filter(Boolean).join('/'), own = routes[matchPattern(routes, canonical(one))];
    if (miss && at < 0 && one !== pathname && own && (!index || own.render === 'build') && appDocumentPath(one, true, routes)) return { status: 301, location: one };
    const render = at >= 0 ? routes[at].render : null;
    // The shell, with its route's render policy, which `serve` renders in its place (`render=request` or `cached`):
    // before a directory's index.html for such a route, since the root's is the shell too; a page built for its
    // path (`render=build`) is served as built.
    if (renderRequests && rendersOnRequest(render) && (yield* shellFile())) return { ...shell, render };
    if (index) return index;
    if ((at >= 0 || (single && page)) && (yield* shellFile())) return { ...shell, render };
    // A miss: the notfound route's page, with 404, rendered per request where it is declared so.
    const notfound = routes.find((r) => r.notfound);
    if (renderRequests && miss && page && rendersOnRequest(notfound?.render) && (yield* shellFile())) return { ...shell, status: 404, render: notfound.render };
  } else if (index) return index;
  const missed = miss && ((yield* file('/404.html')) ?? (page ? yield* shellFile() : null));
  return missed ? { ...missed, status: 404 } : null;
}

const rendersOnRequest = (policy) => policy === 'request' || policy === 'cached';

/** The response for an answer that is no file, never stored: a 301 to `location` with the request's query, a 503 to
 * ask again in a second, or the status given. A request that does not ask for HTML (`curl`'s `*\/*`) gets no page,
 * and a site without a 404 page sends nothing: where a browser's would get a page (`navigationStatus` answers 200),
 * that 404 says how to ask for it. */
export async function sendNoFile(req, res, target, { status, location, index }, navigationStatus) {
  const headers = { 'cache-control': 'no-store', ...(index ? { vary: 'Accept' } : {}) };
  if (status === 301) {
    if (req.method === 'GET' || req.method === 'HEAD') res.writeHead(301, { ...headers, location: location + target.search });
    else res.writeHead(404);
  } else if (status === 404 && navigationStatus && target && !acceptsHTML(req.headers.accept) && await navigationStatus() === 200) {
    res.writeHead(404, { ...headers, 'content-type': 'text/plain; charset=utf-8' });
    res.end(`${target.pathname} is a page: ask for it as a browser does, with Accept: text/html (curl -H 'Accept: text/html' …).\n`);
    return;
  } else {
    res.writeHead(status, { ...headers, ...(status === 503 ? { 'retry-after': '1' } : {}) });
  }
  res.end();
}

/** The lines `web-build --out` ends with (LLP 1153 D3): the routes the browser draws, each route a static root
 * cannot render on request, which `serve` renders, then the directory and the rule any static host serves it by, which `serve` applies
 * (`buildTreeFile`). */
export function hostingNotes(dist, serve = 'bun exact.mjs serve') {
  const shown = relative(process.cwd(), dist) || '.', routes = JSON.parse(readFileSync(resolve(dist, 'routes.json'), 'utf8')).routes;
  const base = buildBase(dist);
  const missing = existsSync(resolve(dist, '404.html')) ? '404.html with status 404' : 'status 404, a page with shell.html as its body (the client draws the notfound route)';
  // A public page left at the default reaches its reader last, after the runtime and then its data.
  const client = routes.filter((r) => r.render === 'client' && !r.notfound).map((r) => r.pattern);
  return [
    ...(base === '/' ? [] : [`Mount this directory at ${base}; paths outside it are not this site's. Strip that prefix before applying the file and route rules below.`]),
    ...client.length ? [`${client.join(', ')}: render=client, the default, so the browser draws the page only once app.js and its data have loaded; a page every reader sees alike arrives whole sooner as render=request, which serve renders with the API's answer at each request (docs/recipes/website.md)`] : [],
    ...routes.filter((r) => r.render === 'request' || r.render === 'cached').map((r) => `${r.notfound ? 'notfound' : r.pattern}: render=${r.render}, so serve renders its page ${r.render === 'cached' ? 'and keeps it 60 s' : 'for each request'}; a static host serves its shell, and the client draws it`),
    `${shown}: the site, for any static host. ${serve} ${shown} serves it by the rule a host applies:`,
    `  a file at the path; else, for a browser's navigation to a path a route in routes.json matches, shell.html with status 200; else ${missing}.`,
    '  A host with a single fallback page serves shell.html for every page it lacks; the client then draws the notfound route.',
    '  routes.json `files` names the files named by their content: a host may cache them for good (Cache-Control: public, max-age=31536000, immutable), and keeps those of earlier builds for pages still open (LLP 1153.004).',
  ];
}
