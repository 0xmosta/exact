// Installs `ts-fetch.js`'s `fetch` onto `appGlobal` during import evaluation,
// before `__APP_TS__` and its dependencies run (#2496).
import { fetch, useFetch } from './ts-fetch.js';
useFetch(fetch);
export { fetch };
