// The thread `serve` renders its pages in (render.mjs `workerPages`, LLP 1153.001 D9). It answers each message of
// the server's thread: a page from `sitePages`, a navigation's stream as its head and then the rest, or a waiting
// page's answers.
import { workerData } from 'node:worker_threads';
import { sitePages } from './render.mjs';

const pages = sitePages(workerData);
// What a render threw may be a page's own value: one that cannot be read as text is still an error to tell.
const told = error => { try { return String(error?.message ?? error); } catch { return 'the render threw a value that has no text'; } };
self.onmessage = async ({ data: { type, id, generation, location, headers, path } }) => {
  const send = (type, value) => postMessage({ type, id, value });
  // Before any work, so the server hears from a thread that goes from one computing render to the next.
  send('begun');
  try {
    if (type === 'answers') return send('result', pages.answers(path));
    const page = await pages(generation, location, name => headers[name]);
    if (!page?.stream) return send('result', page);
    const { stream, ...fields } = page, parts = stream.getReader();
    send('head', { fields, head: (await parts.read()).value });
    for (let part; !(part = await parts.read()).done;) send('rest', part.value);
    send('end');
  } catch (error) { send('error', told(error)); }
};
postMessage({ type: 'ready' });
