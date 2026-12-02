// What symbols.js reads from the runtime besides image-link.js's names, put on the link the same way by an app whose
// plan can show a symbol. One that only tints rasters links image-link.js alone.
import './image-link.js';
import { PropHooks, data, inflight, onMount } from './rt.js';
import { rt } from './rt-link.js';
Object.assign(rt, { PropHooks, data, inflight, onMount });
